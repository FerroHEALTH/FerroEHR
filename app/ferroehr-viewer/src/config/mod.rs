// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The viewer's own configuration file.
//!
//! It holds `[server]`, the proxies in front of the viewer, `[site]`, what
//! the frame names, `[cdr]`, the FerroEHR CDR it is a client of, `[sign_in]`,
//! the ways a user signs in, `[terminology]`, the server a form takes its
//! codes from, and `ferrohealth-session`'s `[oidc]` and `[session]`.
//!
//! The file is the one `FERROEHR_VIEWER_CONFIG` names, with
//! `FERROEHR_VIEWER__<SECTION>__<KEY>` overrides and the `_file` rule for
//! every secret (`ferrohealth-config`). What Laravel for Rust owns (the
//! listener, `APP_KEY`, `APP_URL`, the log) is read from its own `APP_*`,
//! `SERVER_*` and `LOG_*` variables. No specification governs the shape:
//! our own design.
//!
//! ```toml
//! [server]
//! trusted_proxies = ["10.0.0.5"]
//!
//! [site]
//! organisation = "Acme Hospital"
//! profile_url = "https://smart.example.org/profile"
//! time_zone = "Europe/Amsterdam"
//! territory = "NL"
//! products = [{ id = "ferrosmart", url = "https://smart.example.org/" }]
//!
//! [cdr]
//! base_url = "https://cdr.example.org/ferroehr/rest/"
//! timeout = "20s"
//!
//! [cdr.tls]
//! trust_roots_file = "/etc/ferroehr-cdr-ca/ca.crt"
//!
//! [sign_in]
//! basic = false
//!
//! # A public demo alone: the account its sign-in page shows to everyone.
//! # It needs `basic = true`.
//! # [sign_in.demo_account]
//! # username = "demo"
//! # password = "demo"
//! # note = "Demo data only, reset every night."
//! # links = [{ label = "Documentation", href = "https://ferroehr.eu/docs/latest/" }]
//!
//! [oidc]
//! issuer = "https://smart.example.org"
//! client_id = "ferroehr-viewer"
//! client_secret_file = "/run/secrets/oidc-client"
//! redirect_uri = "https://viewer.example.org/auth/callback"
//!
//! [session]
//! store = "memory"
//! idle_timeout = "30min"
//! absolute_timeout = "12h"
//!
//! [terminology.endpoint]
//! url = "https://terminology.example.org/r4b"
//! ```

pub mod error;

use std::collections::BTreeMap;
use std::time::Duration;

use ferrohealth_config::loader::Loader;
use ferrohealth_config::tls::TlsClientSection;
use ferrohealth_server::client_address::TrustedProxy;
use ferrohealth_session::config::client::OidcSettings;
use ferrohealth_session::config::oidc::OidcSection;
use ferrohealth_session::config::session::{SessionSection, SessionSettings};
use ferrohealth_smart::client::PresentedTls;
use ferrohealth_smart::config::{ServerTls, TlsBuilder};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::config::error::Error;
use crate::terminology::{Terminology, TerminologySection};

/// The prefix of the viewer's variables: `FERROEHR_VIEWER_CONFIG` names the
/// file and `FERROEHR_VIEWER__` overrides a key.
pub const PREFIX: &str = "FERROEHR_VIEWER";

/// The viewer's file as written.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// `[server]`: the proxies in front of the viewer.
    pub server: Server,
    /// `[site]`: the organisation, the user's profile, the site's time zone
    /// and the products the site runs beside FerroEHR.
    pub site: Site,
    /// `[cdr]`: the FerroEHR CDR the viewer is a client of.
    pub cdr: Cdr,
    /// `[sign_in]`: the ways a user signs in.
    pub sign_in: SignInSection,
    /// `[oidc]`: the OpenID Provider users sign in at; without it the viewer
    /// offers no provider button.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oidc: Option<OidcSection>,
    /// `[session]`: the store and the lifetimes of a user's session.
    pub session: SessionSection,
    /// `[launch]`: the SMART apps a patient's record launches through
    /// FerroSMART, under the `[oidc]` client.
    pub launch: crate::launch::LaunchSection,
    /// `[terminology]`: the FHIR terminology server the care role field takes
    /// its codes from; without it the field offers the general role alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminology: Option<TerminologySection>,
}

/// `[server]`, what the viewer knows of the proxy that ends its TLS.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    /// The proxies whose `X-Forwarded-For` and `X-Forwarded-Proto` are
    /// believed, each an address or a CIDR block. Empty, the headers of every
    /// request are ignored. The viewer reads no other forwarded header.
    pub trusted_proxies: Vec<TrustedProxy>,
}

/// `[site]`, which every page's frame shows. It holds no secret and no
/// identity, so it reaches the browser as written.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Site {
    /// The organisation's name, under the product in the sidebar.
    pub organisation: String,
    /// The user's profile page at FerroSMART, the user menu's Profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_url: Option<String>,
    /// The IANA time zone dates are shown in for a user who chose none.
    pub time_zone: String,
    /// The country the site cares in, an ISO 3166-1 alpha-2 code, which
    /// every composition the viewer writes records as its `territory`;
    /// without it the viewer writes no composition.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub territory: Option<String>,
    /// The other FerroHEALTH products the site runs, for the switcher.
    pub products: Vec<Sibling>,
}

impl Default for Site {
    fn default() -> Self {
        Self {
            organisation: String::new(),
            profile_url: None,
            time_zone: String::from("UTC"),
            territory: None,
            products: Vec::new(),
        }
    }
}

/// A FerroHEALTH product beside FerroEHR, named by its id alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Product {
    /// The bridge, `ferrobridge`.
    Ferrobridge,
    /// The federation gateway, `ferrofed`.
    Ferrofed,
    /// The identity index, `ferropix`.
    Ferropix,
    /// The authorization server, `ferrosmart`.
    Ferrosmart,
    /// The task planning server, `ferrotask`.
    Ferrotask,
    /// The terminology server, `ferroterm`.
    Ferroterm,
}

/// A product the site runs, with its console's address.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sibling {
    /// Which product it is.
    pub id: Product,
    /// Its console's address.
    pub url: String,
}

/// `[cdr]` as written.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Cdr {
    /// The CDR's product root, under which it serves the openEHR API at
    /// `openehr/v1/`, its extensions at `extensions/v1/` and its public
    /// status at `status`.
    pub base_url: String,
    /// The product root as a browser reaches it. The viewer links to the CDR
    /// only below this address, and to nothing of the CDR when it is unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_base_url: Option<String>,
    /// The CDR's management surface, its base path included; `/management/`
    /// on the origin of `base_url` when unset.
    ///
    /// The CDR can serve that surface from a listener of its own
    /// (`management.listen`) and under another path (`management.base_path`),
    /// so this names the whole address. No openEHR specification governs a
    /// management surface: our own design.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub management_base_url: Option<String>,
    /// How long one call to the CDR may take, less than [`REQUEST_LIMIT`].
    pub timeout: ferrohealth_config::units::Duration,
    /// The purpose of use every request a user makes declares, a code the CDR
    /// lists at `GET {extensions}access/purposes`; without it the viewer
    /// declares none, and a policy that requires a purpose refuses each access.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose_of_use: Option<String>,
    /// `[cdr.tls]`: the trust roots beside the platform's, the client
    /// certificate and the TLS floor of the connection to the CDR.
    pub tls: TlsClientSection,
}

impl Default for Cdr {
    fn default() -> Self {
        Self {
            base_url: String::from("http://127.0.0.1:8080/ferroehr/rest/"),
            public_base_url: None,
            management_base_url: None,
            timeout: ferrohealth_config::units::Duration::from_secs(20),
            purpose_of_use: None,
            tls: TlsClientSection::default(),
        }
    }
}

/// `[sign_in]` as written.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SignInSection {
    /// Whether the sign-in page offers the form for a CDR account, whose
    /// user name and password the CDR checks with HTTP Basic.
    pub basic: bool,
    /// `[sign_in.demo_account]`: the account of a public demo, which the
    /// sign-in page shows to every visitor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub demo_account: Option<DemoAccount>,
}

/// `[sign_in.demo_account]`: what the sign-in page of a public demo shows.
///
/// The page shows it only where an operator writes it here. It is never
/// derived from the CDR or from its profile, so no deployment publishes an
/// account by accident. The password is public by intent, so it is no
/// secret of the file and reaches the browser as written.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DemoAccount {
    /// The account's user name.
    pub username: String,
    /// The account's password.
    pub password: String,
    /// What a visitor should know of the demo, such as when its data is
    /// reset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Where a visitor reads more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<DemoLink>,
}

/// A link beside the demo account.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DemoLink {
    /// The words of the link.
    pub label: String,
    /// Its address, an http or https URL.
    pub href: String,
}

/// The checked settings the viewer runs on.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The proxies in front of the viewer.
    pub server: Server,
    /// What the frame names.
    pub site: Site,
    /// The CDR.
    pub cdr: CdrSettings,
    /// The ways a user signs in.
    pub sign_in: SignInSection,
    /// The session's store and lifetimes.
    pub session: SessionSettings,
    /// The provider, when one is configured.
    pub oidc: Option<OidcSettings>,
    /// The launcher of SMART apps, when `[launch]` lists one.
    pub launch: Option<crate::launch::Launcher>,
    /// The terminology server, when `[terminology]` names one.
    pub terminology: Terminology,
}

/// How long the viewer works on one request before it ends it with its error
/// page (`503`).
///
/// A call to the CDR ends sooner, so that a page says which part did not read.
// NOTE: laravel-rust 0.6 middleware.md, "Timeouts": the framework's own limit is as long, and it
// offers no value to read it from.
pub const REQUEST_LIMIT: Duration = Duration::from_secs(30);

/// `[cdr]` checked.
#[derive(Debug, Clone)]
pub struct CdrSettings {
    /// The CDR's product root, ending in `/`.
    pub root: Url,
    /// The product root as a browser reaches it, ending in `/`.
    pub public_root: Option<Url>,
    /// The CDR's management surface, ending in `/`.
    pub management: Url,
    /// How long one call may take.
    pub timeout: Duration,
    /// The purpose of use each request declares, when one is configured.
    pub purpose_of_use: Option<String>,
    /// The TLS configuration `[cdr.tls]` builds, which keeps the CDR's
    /// origin cleared for revocation when its roots ask for that.
    pub tls: PresentedTls,
}

impl Config {
    /// Reads the file `FERROEHR_VIEWER_CONFIG` names and the process
    /// environment; without the variable only the defaults and the
    /// environment stand.
    ///
    /// # Errors
    /// Returns [`Error::Load`] with every refusal of the loader.
    pub fn load() -> Result<Self, Error> {
        Ok(Loader::new(PREFIX)?.load::<Self>(None)?.into_parts().0)
    }

    /// Reads `text` as the file and `environment` over it, for a test that
    /// states both.
    ///
    /// # Errors
    /// Returns [`Error::Load`] with every refusal of the loader.
    pub fn from_sources(
        text: Option<&str>,
        environment: &BTreeMap<String, String>,
    ) -> Result<Self, Error> {
        Ok(Loader::new(PREFIX)?
            .load_sources::<Self>(text, None, environment)?
            .into_parts()
            .0)
    }

    /// Checks every section into the settings the viewer runs on.
    ///
    /// # Errors
    /// Returns [`Error::Url`] or [`Error::UrlShape`] for an address that is
    /// not an http or https root, [`Error::Zero`] for a zero timeout,
    /// [`Error::CdrTimeout`] for one that is not below [`REQUEST_LIMIT`],
    /// [`Error::Purpose`] for a purpose of use that is no code,
    /// [`Error::TimeZone`] for a zone the IANA database does not hold,
    /// [`Error::Territory`] for a territory of no ISO 3166-1 code,
    /// [`Error::Tls`] for a `[cdr.tls]` file that does not read,
    /// [`Error::NoSignIn`] when neither a provider nor the Basic form is
    /// offered, [`Error::DemoAccount`] for a demo account no visitor can use,
    /// [`Error::Session`] for a refused `[oidc]` or `[session]`,
    /// [`Error::Launch`] for a refused `[launch]`, and [`Error::Terminology`]
    /// for a refused `[terminology]`.
    pub fn resolve(&self) -> Result<Settings, Error> {
        let root = base_url("cdr.base_url", &self.cdr.base_url)?;
        let public_root = self
            .cdr
            .public_base_url
            .as_ref()
            .map(|url| base_url("cdr.public_base_url", url))
            .transpose()?;
        let management = match &self.cdr.management_base_url {
            Some(url) => base_url("cdr.management_base_url", url)?,
            None => root.join("/management/").map_err(|source| Error::Url {
                key: "cdr.base_url",
                source,
            })?,
        };
        let timeout = match self.cdr.timeout.as_millis() {
            0 => return Err(Error::Zero { key: "cdr.timeout" }),
            millis => Duration::from_millis(millis),
        };
        if timeout >= REQUEST_LIMIT {
            return Err(Error::CdrTimeout {
                limit: REQUEST_LIMIT.as_secs(),
            });
        }
        if let Some(code) = &self.cdr.purpose_of_use
            && (code.is_empty() || !code.bytes().all(|byte| byte.is_ascii_graphic()))
        {
            return Err(Error::Purpose);
        }
        if let Some(profile) = &self.site.profile_url {
            base_url("site.profile_url", profile)?;
        }
        for sibling in &self.site.products {
            base_url("site.products.url", &sibling.url)?;
        }
        if jiff::tz::TimeZone::get(&self.site.time_zone).is_err() {
            return Err(Error::TimeZone);
        }
        // NOTE: RM 1.2.0 COMPOSITION.territory: a CODE_PHRASE of the openEHR code set
        // "countries", ISO 3166-1, so the site names one of its codes.
        if let Some(territory) = &self.site.territory
            && !openehr_term::bundle::openehr().is_valid_external_code("countries", territory)
        {
            return Err(Error::Territory);
        }
        // NOTE: ferrohealth-smart 0.45 PresentedTls::clear: the revocation check of the
        // CDR's origin starts at the first call, on the runtime that serves it.
        let tls = ServerTls
            .build("cdr.tls", &self.cdr.tls, &[])
            .map_err(|source| Error::Tls { source })?;
        if self.oidc.is_none() && !self.sign_in.basic {
            return Err(Error::NoSignIn);
        }
        if let Some(account) = &self.sign_in.demo_account {
            self.sign_in.check_demo_account(account)?;
        }
        let oidc = self
            .oidc
            .as_ref()
            .map(|oidc| oidc.check_with_tls(&ServerTls).map_err(Error::from))
            .transpose()?;
        let launch = crate::launch::Launcher::from_sections(&self.launch, self.oidc.as_ref())?;
        Ok(Settings {
            server: self.server.clone(),
            site: self.site.clone(),
            cdr: CdrSettings {
                root,
                public_root,
                management,
                timeout,
                purpose_of_use: self.cdr.purpose_of_use.clone(),
                tls,
            },
            sign_in: self.sign_in.clone(),
            session: self.session.check()?,
            oidc,
            launch,
            terminology: Terminology::from_section(self.terminology.as_ref())
                .map_err(|source| Error::Terminology(Box::new(source)))?,
        })
    }
}

impl SignInSection {
    /// Checks that a visitor can use `account`: the page has the form it is
    /// typed in, and nothing it shows is empty.
    fn check_demo_account(&self, account: &DemoAccount) -> Result<(), Error> {
        let refused = |reason| Err(Error::DemoAccount { reason });
        if !self.basic {
            return refused("needs `sign_in.basic = true`, the form a visitor types it in");
        }
        if account.username.is_empty() || account.password.is_empty() {
            return refused("must name a `username` and a `password`");
        }
        for link in &account.links {
            if link.label.is_empty() {
                return refused("must give every link a `label`");
            }
            base_url("sign_in.demo_account.links.href", &link.href)?;
        }
        Ok(())
    }
}

fn base_url(key: &'static str, text: &str) -> Result<Url, Error> {
    let mut url = Url::parse(text).map_err(|source| Error::Url { key, source })?;
    let shape = |reason| Error::UrlShape { key, reason };
    if !matches!(url.scheme(), "http" | "https") {
        return Err(shape("must be an http or https URL"));
    }
    if url.host().is_none() {
        return Err(shape("must name a host"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(shape("must not carry userinfo"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(shape("must not carry a query or a fragment"));
    }
    // NOTE: RFC 3986 §5.2.3: a reference merges with the base path up to its
    // last `/`, so the base ends in one or its last segment would be dropped.
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(text: &str) -> Result<Settings, Error> {
        crate::viewer::install_tls_provider();
        let signed = format!("[sign_in]\nbasic = true\n{text}");
        Config::from_sources(Some(&signed), &BTreeMap::new())?.resolve()
    }

    #[test]
    fn the_base_url_gains_its_closing_slash() {
        let settings = resolved("[cdr]\nbase_url = \"https://cdr.example.org/ferroehr/rest\"\n")
            .expect("the file is valid");
        assert_eq!(
            "https://cdr.example.org/ferroehr/rest/",
            settings.cdr.root.as_str()
        );
    }

    #[test]
    fn the_management_surface_is_on_the_cdrs_origin_unless_the_file_names_it() {
        let settings = resolved("[cdr]\nbase_url = \"https://cdr.example.org/ferroehr/rest/\"\n")
            .expect("the file is valid");
        assert_eq!(
            "https://cdr.example.org/management/",
            settings.cdr.management.as_str()
        );
        let own = resolved("[cdr]\nmanagement_base_url = \"http://cdr.example.org:9464/ops\"\n")
            .expect("the file is valid");
        assert_eq!(
            "http://cdr.example.org:9464/ops/",
            own.cdr.management.as_str()
        );
    }

    #[test]
    fn a_management_address_that_is_no_web_address_is_refused() {
        let refused = resolved("[cdr]\nmanagement_base_url = \"/ops\"\n");
        assert!(
            matches!(
                refused,
                Err(Error::Url {
                    key: "cdr.management_base_url",
                    ..
                })
            ),
            "{refused:?}"
        );
    }

    #[test]
    fn a_purpose_of_use_is_one_code() {
        let settings = resolved("[cdr]\npurpose_of_use = \"TREAT\"\n").expect("the file is valid");
        assert_eq!(settings.cdr.purpose_of_use.as_deref(), Some("TREAT"));
        for refused in ["", "TREAT ETREAT"] {
            let refused = resolved(&format!("[cdr]\npurpose_of_use = \"{refused}\"\n"));
            assert!(matches!(refused, Err(Error::Purpose)), "{refused:?}");
        }
    }

    #[test]
    fn a_base_url_with_userinfo_is_refused() {
        let refused = resolved("[cdr]\nbase_url = \"https://a:b@cdr.example.org/\"\n");
        assert!(
            matches!(
                refused,
                Err(Error::UrlShape {
                    key: "cdr.base_url",
                    ..
                })
            ),
            "{refused:?}"
        );
    }

    #[test]
    fn a_cdr_timeout_stays_below_the_limit_of_a_request() {
        for refused in ["30s", "2min"] {
            let error = resolved(&format!("[cdr]\ntimeout = \"{refused}\"\n"))
                .expect_err("a timeout that cannot take effect");
            assert_eq!(
                error.to_string(),
                "`cdr.timeout` must be less than 30 seconds, after which the viewer ends a request",
                "{refused}"
            );
        }
        for held in ["29s", "20s"] {
            assert!(
                resolved(&format!("[cdr]\ntimeout = \"{held}\"\n")).is_ok(),
                "{held}"
            );
        }
        let default: Duration = Duration::from_millis(Cdr::default().timeout.as_millis());
        assert!(default < REQUEST_LIMIT, "the default takes effect");
    }

    #[test]
    fn a_zero_timeout_is_refused() {
        let refused = resolved("[cdr]\ntimeout = \"0s\"\n");
        assert!(
            matches!(refused, Err(Error::Zero { key: "cdr.timeout" })),
            "{refused:?}"
        );
    }

    #[test]
    fn a_time_zone_the_database_does_not_hold_is_refused() {
        let refused = resolved("[site]\ntime_zone = \"Europe/Atlantis\"\n");
        assert!(matches!(refused, Err(Error::TimeZone)), "{refused:?}");
        let held = resolved("[site]\ntime_zone = \"Europe/Amsterdam\"\n");
        assert!(held.is_ok(), "{held:?}");
    }

    #[test]
    fn a_territory_of_no_country_code_is_refused() {
        let refused = resolved("[site]\nterritory = \"XQ\"\n");
        assert!(matches!(refused, Err(Error::Territory)), "{refused:?}");
        let held = resolved("[site]\nterritory = \"NL\"\n");
        assert!(held.is_ok(), "{held:?}");
    }

    #[test]
    fn a_viewer_with_no_way_to_sign_in_is_refused() {
        crate::viewer::install_tls_provider();
        let refused = Config::from_sources(Some(""), &BTreeMap::new())
            .expect("an empty file reads")
            .resolve();
        assert!(matches!(refused, Err(Error::NoSignIn)), "{refused:?}");
    }

    const DEMO: &str = "[sign_in.demo_account]\nusername = \"demo\"\npassword = \"demo\"\n";

    #[test]
    fn a_demo_account_stands_only_where_the_file_names_it() {
        let silent = resolved("").expect("the file is valid");
        assert_eq!(None, silent.sign_in.demo_account);
        let shown = resolved(DEMO).expect("the file is valid");
        let account = shown.sign_in.demo_account.expect("the file names one");
        assert_eq!(
            ("demo", "demo"),
            (account.username.as_str(), account.password.as_str())
        );
        assert_eq!((None, 0), (account.note, account.links.len()));
    }

    #[test]
    fn a_demo_account_no_visitor_can_use_is_refused() {
        for demo in [
            "[sign_in.demo_account]\nusername = \"\"\npassword = \"demo\"\n",
            "[sign_in.demo_account]\nusername = \"demo\"\npassword = \"\"\n",
            &format!("{DEMO}links = [{{ label = \"\", href = \"https://example.org/\" }}]\n"),
        ] {
            let refused = resolved(demo);
            assert!(
                matches!(refused, Err(Error::DemoAccount { .. })),
                "{refused:?}"
            );
        }
    }

    #[test]
    fn a_demo_account_without_the_form_is_refused() {
        crate::viewer::install_tls_provider();
        let oidc = "[oidc]\nissuer = \"https://smart.example.org\"\nclient_id = \"viewer\"\nredirect_uri = \"https://viewer.example.org/auth/callback\"\n";
        let refused = Config::from_sources(Some(&format!("{DEMO}{oidc}")), &BTreeMap::new())
            .expect("the file reads")
            .resolve();
        assert!(
            matches!(refused, Err(Error::DemoAccount { .. })),
            "{refused:?}"
        );
    }

    #[test]
    fn a_demo_link_that_is_no_web_address_is_refused() {
        let refused = resolved(&format!(
            "{DEMO}links = [{{ label = \"Docs\", href = \"javascript:alert(1)\" }}]\n"
        ));
        assert!(
            matches!(
                refused,
                Err(Error::UrlShape {
                    key: "sign_in.demo_account.links.href",
                    ..
                })
            ),
            "{refused:?}"
        );
    }

    #[test]
    fn a_product_the_family_does_not_have_is_refused() {
        let refused = Config::from_sources(
            Some("[site]\nproducts = [{ id = \"ferroehr\", url = \"https://x.example.org/\" }]\n"),
            &BTreeMap::new(),
        );
        assert!(matches!(refused, Err(Error::Load(_))), "{refused:?}");
    }

    #[test]
    fn a_cdr_trust_root_that_does_not_read_is_refused() {
        let refused = resolved(
            "[cdr.tls]\ntrust_roots_without_revocation_file = \"/nonexistent/ferroehr-viewer-ca.crt\"\n",
        );
        assert!(matches!(refused, Err(Error::Tls { .. })), "{refused:?}");
    }

    #[test]
    fn a_cdr_tls_table_with_an_unknown_key_is_refused() {
        let refused = Config::from_sources(Some("[cdr.tls]\ntrust = \"x\"\n"), &BTreeMap::new());
        assert!(matches!(refused, Err(Error::Load(_))), "{refused:?}");
    }

    #[test]
    fn a_terminology_server_without_an_address_is_refused() {
        let refused = resolved("[terminology]\n");
        assert!(matches!(refused, Err(Error::Terminology(_))), "{refused:?}");
        let held =
            resolved("[terminology.endpoint]\nurl = \"https://terminology.example.org/r4b\"\n");
        assert!(held.is_ok(), "{held:?}");
    }

    #[test]
    fn an_unknown_key_is_refused() {
        let refused = Config::from_sources(Some("[cdr]\nbase = \"x\"\n"), &BTreeMap::new());
        assert!(matches!(refused, Err(Error::Load(_))), "{refused:?}");
    }
}
