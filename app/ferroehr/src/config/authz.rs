// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Authorization configuration ([`AuthzConfig`]).
//!
//! The `[authz]` section of the one server configuration tree, with no loader of
//! its own. No openEHR spec governs RBAC, so this is our own design.
//!
//! NOTE: the management surface is NOT governed here — `[management]`
//! (`[management.endpoints]`, one level per endpoint) is its single authority,
//! enforced by the per-route guard in `ferroehr-rest`.

use serde::{Deserialize, Serialize};

use crate::party_binding::grants::operation::GrantCeiling;

/// The server-wide disposition for an EHR that carries no
/// `ACCESS_CONTROL_SETTINGS` of its own — the `ehr_access_default` tri-state's
/// two states.
///
/// NOTE: no openEHR spec governs this — our own design/extension; ITS-REST
/// mandates no authorization scheme, and RM `master07` only defines the
/// per-EHR object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum EhrAccessDefault {
    /// Any caller the coarse layers already admitted reaches the EHR. The
    /// default, because it is what every existing deployment runs.
    #[default]
    Open,
    /// A setting-less EHR is reachable only by a caller holding
    /// `rbac.admin_role`.
    ///
    /// The admin carve-out is deliberate: a plain deny would make an EHR that
    /// carries no settings unreachable by anyone, including the operator who
    /// would author the settings that fix it — a default-deny posture nobody
    /// can climb out of is an outage, not a control.
    Restricted,
}

/// The coarse role-based access-control settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "trust")))]
pub struct RbacConfig {
    /// Master switch of the coarse role gate, active only when auth is enabled
    /// (`FERROEHR__AUTHZ__RBAC__ENABLED`, default `true`).
    ///
    /// Disabling it lets every authenticated caller use every enabled surface,
    /// which the deployment posture reports as `rbac_off`. The per-EHR keys
    /// [`Self::ehr_access_default`] and [`Self::admin_role`] apply either way.
    pub enabled: bool,
    /// The role required for Admin-class operations (default `ADMIN`).
    pub admin_role: String,
    /// The role marking a principal as read-only (default `READONLY`): a caller
    /// carrying it is refused on every write operation even when it also holds
    /// granting roles (a restriction overrides a grant). Supports the
    /// conformance catalogue's authorization-separation cases.
    pub readonly_role: String,
    /// The issuers whose role claims may grant `admin_role`, each the name of
    /// an `[auth.issuer.<name>]`
    /// table of an issuer other than a `federation` one; empty, the default,
    /// lets no token grant them.
    pub role_issuers: Vec<String>,
    /// The Basic user of `[[auth.basic.users]]` that holds `admin_role` and
    /// `[auth] product_scope` from this file
    /// (`FERROEHR__AUTHZ__RBAC__FIRST_ADMIN`, default unset).
    ///
    /// No policy grant gives `admin_role`, so this user is the administrator
    /// who writes the first policy parties through the Demographic API.
    /// Beside an `[auth.issuer.<name>.party]` table it is a person's credential, mapped by
    /// `[[authz.party_binding.basic_user]]` to the key of a `PERSON` that SCIM
    /// provisions after the operator grant (`ferroehr party-binding grant`).
    /// With no such table it is the one Basic user that signs in without a
    /// `PERSON`, and the server warns of it.
    /// Unset, no Basic user holds `admin_role`. Our own design.
    pub first_admin: Option<String>,
    /// What an EHR carrying no `ACCESS_CONTROL_SETTINGS` admits (default
    /// `open`).
    ///
    /// A newly created EHR carries none, so this is the disposition that
    /// actually governs most records. `restricted` lets a deployment choose
    /// object-level default-deny ONCE, instead of authoring a settings object
    /// per EHR — which was the only way to reach that posture, and is the
    /// asymmetry this key removes (OWASP Insecure Direct Object Reference
    /// Prevention Cheat Sheet: an unpredictable id is not itself an access
    /// control).
    ///
    /// It applies whether or not [`Self::enabled`] is set, because the per-EHR
    /// gate runs without the coarse one; with authentication off nothing could
    /// enforce `restricted`, so that combination is refused at boot.
    pub ehr_access_default: EhrAccessDefault,
}

impl Default for RbacConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            admin_role: "ADMIN".to_owned(),
            readonly_role: "READONLY".to_owned(),
            role_issuers: Vec::new(),
            first_admin: None,
            ehr_access_default: EhrAccessDefault::Open,
        }
    }
}

impl RbacConfig {
    /// The privileged roles, upper-cased: `admin_role`, which a
    /// `hold_roles` grant never gives.
    #[must_use]
    pub fn privileged_roles(&self) -> Vec<String> {
        vec![self.admin_role.trim().to_uppercase()]
    }
}

/// The ceiling on what the policy grants may grant (`[authz.grants]`).
///
/// A grant is an operation of the draft access terminology
/// (`openehr_access`) coded in the credentials of a `CAPABILITY`, which
/// an administrator manages through the Demographic API. This key is the
/// trust bound the party store cannot raise: a commit of a capability coding
/// an operation it does not list is refused, and one already stored is never
/// honoured, so a compromised administrator account grants no more than the
/// operator allows. No openEHR spec gives a capability an authorization
/// meaning: our own design.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "trust")))]
#[serde(default, deny_unknown_fields)]
pub struct GrantsConfig {
    /// The operations the party store may grant
    /// (`FERROEHR__AUTHZ__GRANTS__ALLOWED`, comma-separated).
    ///
    /// The operations are the codes of `openehr_access`
    /// ([`crate::party_binding::grants::operation::Operation`]). The default
    /// allows only `commit_composition`, which lets a client write the
    /// templates its grant names and nothing else: every other operation
    /// reaches beyond one system's own writes, so each is allowed by name. An
    /// empty list lets the store grant nothing.
    pub allowed: Vec<crate::party_binding::grants::operation::Operation>,
}

impl Default for GrantsConfig {
    fn default() -> Self {
        Self {
            allowed: vec![crate::party_binding::grants::operation::Operation::CommitComposition],
        }
    }
}

impl GrantsConfig {
    /// The ceiling these operations set, reserving the privileged roles of
    /// `rbac` ([`RbacConfig::privileged_roles`]).
    #[must_use]
    pub fn ceiling(&self, rbac: &RbacConfig) -> GrantCeiling {
        GrantCeiling::new(self.allowed.iter().copied()).with_reserved_roles(rbac.privileged_roles())
    }
}

/// How the authorization server authenticates a client at its token endpoint,
/// by the OAuth token endpoint authentication method names (RFC 7591 §2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ClientAuthentication {
    /// A JWT the client signs with its private key (RFC 7523 §2.2).
    #[default]
    PrivateKeyJwt,
    /// Mutual TLS with a certificate a CA issued (RFC 8705 §2.1).
    TlsClientAuth,
    /// Mutual TLS with a self-signed certificate (RFC 8705 §2.2).
    SelfSignedTlsClientAuth,
}

/// One `[[authz.strong_clients]]` table: a system client that authenticates
/// by strong client authentication, which the person-assurance minimum of
/// `[authz.assurance]` does not hold.
///
/// EHDS Annex II 3.1 asks for the authentication of health professionals,
/// natural persons; a client acting for nobody cannot step up, and its
/// counterpart is how the authorization server authenticates it. The table
/// states what the authorization server enforces for the client; the CDR
/// holds the client to its issuer, its `client_id` and, where
/// `certificate_bound`, a token bound to the TLS client certificate of the
/// request (RFC 8705 §3). Our own design (#7366).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "trust")))]
pub struct StrongClient {
    /// The `iss` of the client's access tokens.
    pub issuer: String,
    /// The client's `client_id`.
    pub client_id: String,
    /// How the authorization server authenticates the client (default
    /// `private_key_jwt`).
    pub authentication: ClientAuthentication,
    /// Whether the client's token must be bound to the TLS client certificate
    /// of the request (`cnf` `x5t#S256`, RFC 8705 §3); required for the two
    /// mutual-TLS methods (default `false`).
    pub certificate_bound: bool,
}

impl StrongClient {
    /// What the access record names as the exemption this client was
    /// admitted under, in its `assurance_value`.
    #[must_use]
    pub const fn exemption(&self) -> &'static str {
        match (self.authentication, self.certificate_bound) {
            (ClientAuthentication::PrivateKeyJwt, false) => "client-auth:private_key_jwt",
            (ClientAuthentication::PrivateKeyJwt, true) => "client-auth:private_key_jwt+mtls",
            (ClientAuthentication::TlsClientAuth, _) => "client-auth:tls_client_auth",
            (ClientAuthentication::SelfSignedTlsClientAuth, _) => {
                "client-auth:self_signed_tls_client_auth"
            }
        }
    }
}

/// Authorization configuration: the coarse RBAC gate, the assurance floor and
/// the clients outside it, the party binding and the grant ceiling.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct AuthzConfig {
    /// Role-based access control.
    pub rbac: RbacConfig,
    /// The authentication assurance a patient-data request must carry
    /// (`[authz.assurance]`, off by default).
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "trust")))]
    pub assurance: ferrohealth_smart::assurance::AssuranceSection,
    /// The system clients outside the assurance minimum
    /// (`[[authz.strong_clients]]`, none by default).
    pub strong_clients: Vec<StrongClient>,
    /// The party binding: the provider, the namespace and the Basic users'
    /// keys (`[authz.party_binding]`).
    pub party_binding: crate::config::binding::PartyBindingConfig,
    /// The operations the policy grants may grant (`[authz.grants]`).
    pub grants: GrantsConfig,
}

/// A boot-time authorization-configuration error — a hard error that must
/// abort startup rather than silently mis-gate.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AuthzConfigError {
    /// A required role name was blank.
    #[error("authz.rbac.{0} must not be empty")]
    EmptyRole(&'static str),
    /// A `[[authz.strong_clients]]` table names no issuer or no `client_id`.
    #[error("an [[authz.strong_clients]] table must name an issuer and a client_id")]
    UnnamedStrongClient,
    /// A `[[authz.strong_clients]]` table of a mutual-TLS method leaves
    /// `certificate_bound` off, so nothing would hold the token to the
    /// certificate the client authenticated with.
    #[error(
        "the [[authz.strong_clients]] table of client_id {client_id:?} authenticates by mutual \
         TLS and must set certificate_bound = true"
    )]
    UnboundTlsClient {
        /// The client's `client_id`.
        client_id: String,
    },
}

impl AuthzConfig {
    /// Validate the configuration at boot. All defaults are valid.
    ///
    /// # Errors
    /// [`AuthzConfigError`] when a role name is blank, or a strong client
    /// names no issuer or `client_id` or authenticates by mutual TLS with no
    /// certificate binding.
    pub fn validate(&self) -> Result<(), AuthzConfigError> {
        for client in &self.strong_clients {
            if client.issuer.trim().is_empty() || client.client_id.trim().is_empty() {
                return Err(AuthzConfigError::UnnamedStrongClient);
            }
            if client.authentication != ClientAuthentication::PrivateKeyJwt
                && !client.certificate_bound
            {
                return Err(AuthzConfigError::UnboundTlsClient {
                    client_id: client.client_id.clone(),
                });
            }
        }
        if self.rbac.admin_role.trim().is_empty() {
            return Err(AuthzConfigError::EmptyRole("admin_role"));
        }
        if self.rbac.readonly_role.trim().is_empty() {
            return Err(AuthzConfigError::EmptyRole("readonly_role"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn defaults_are_valid() {
        let c = AuthzConfig::default();
        assert!(c.rbac.enabled);
        assert_eq!(c.rbac.admin_role, "ADMIN");
        assert_eq!(c.rbac.readonly_role, "READONLY");
        assert!(c.validate().is_ok());
    }

    #[test]
    fn an_unknown_key_is_refused() {
        for text in [
            "colour = \"blue\"\n",
            "[rbac]\ncolour = \"blue\"\n",
            "[colour]\n",
        ] {
            let err = toml::from_str::<AuthzConfig>(text).expect_err("an unknown key");
            assert!(
                err.to_string().contains("unknown field `colour`"),
                "{text}: {err}"
            );
        }
    }

    /// A strong client names its issuer and `client_id`, and a mutual-TLS
    /// method is refused without a certificate binding.
    #[test]
    fn a_strong_client_is_validated() {
        let parsed: AuthzConfig = toml::from_str(
            "[[strong_clients]]\nissuer = \"https://as.example\"\nclient_id = \"engine\"\n",
        )
        .expect("a strong client parses");
        assert_eq!(
            parsed.strong_clients,
            [StrongClient {
                issuer: "https://as.example".to_owned(),
                client_id: "engine".to_owned(),
                authentication: ClientAuthentication::PrivateKeyJwt,
                certificate_bound: false,
            }]
        );
        assert!(parsed.validate().is_ok());
        let with = |client: StrongClient| AuthzConfig {
            strong_clients: vec![client],
            ..AuthzConfig::default()
        };
        let named = StrongClient {
            issuer: "https://as.example".to_owned(),
            client_id: "engine".to_owned(),
            ..StrongClient::default()
        };
        assert_eq!(
            with(StrongClient {
                issuer: " ".to_owned(),
                ..named.clone()
            })
            .validate(),
            Err(AuthzConfigError::UnnamedStrongClient)
        );
        assert_eq!(
            with(StrongClient {
                authentication: ClientAuthentication::TlsClientAuth,
                ..named.clone()
            })
            .validate(),
            Err(AuthzConfigError::UnboundTlsClient {
                client_id: "engine".to_owned()
            })
        );
        assert!(
            with(StrongClient {
                authentication: ClientAuthentication::SelfSignedTlsClientAuth,
                certificate_bound: true,
                ..named
            })
            .validate()
            .is_ok()
        );
        let unknown = toml::from_str::<AuthzConfig>(
            "[[strong_clients]]\nissuer = \"i\"\nclient_id = \"c\"\nsecret = \"s\"\n",
        )
        .expect_err("an unknown key");
        assert!(
            unknown.to_string().contains("unknown field `secret`"),
            "{unknown}"
        );
    }

    #[test]
    fn blank_admin_role_rejected() {
        let c = AuthzConfig {
            rbac: RbacConfig {
                admin_role: "  ".to_owned(),
                ..RbacConfig::default()
            },
            ..AuthzConfig::default()
        };
        assert_eq!(c.validate(), Err(AuthzConfigError::EmptyRole("admin_role")));
    }

    #[test]
    fn blank_readonly_role_rejected() {
        let c = AuthzConfig {
            rbac: RbacConfig {
                readonly_role: "  ".to_owned(),
                ..RbacConfig::default()
            },
            ..AuthzConfig::default()
        };
        assert_eq!(
            c.validate(),
            Err(AuthzConfigError::EmptyRole("readonly_role"))
        );
    }

    /// Every section here carries a container-level `#[serde(default)]`, which
    /// serde fills from the struct's own [`Default`] — so the `Default` impl is
    /// the single source of defaults and no field needs its own default
    /// attribute. A partially-specified table must therefore leave every
    /// unmentioned key at its `Default` value.
    #[test]
    fn a_partial_table_falls_back_to_the_default_impl() {
        let parsed: AuthzConfig =
            toml::from_str("[rbac]\nadmin_role = \"OPERATOR\"\n\n[grants]\nallowed = []\n")
                .expect("partial authz table");

        let default = AuthzConfig::default();
        // The specified keys took the file's values.
        assert_eq!(parsed.rbac.admin_role, "OPERATOR");
        assert_eq!(parsed.grants.allowed, []);
        // Every unmentioned key came from the Default impl, not from
        // `<field type>::default()` (which would be `false`/`0`/empty).
        assert_eq!(parsed.rbac.enabled, default.rbac.enabled);
        assert_eq!(parsed.rbac.readonly_role, default.rbac.readonly_role);
        assert_eq!(
            parsed.rbac.ehr_access_default,
            default.rbac.ehr_access_default
        );
    }
}
