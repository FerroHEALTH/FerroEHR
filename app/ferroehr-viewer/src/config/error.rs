// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Why the viewer's file was refused, by the key it names.

/// A refusal of the viewer's file or of its start.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The loader refused the file or an override.
    #[error("the configuration could not be read")]
    Load(#[source] Box<ferrohealth_config::error::ConfigError>),
    /// `ferrohealth-session` refused `[oidc]` or `[session]`.
    #[error("the sign-in configuration is refused")]
    Session(#[source] Box<ferrohealth_session::config::ConfigError>),
    /// A URL that does not parse.
    #[error("`{key}` is not a URL")]
    Url {
        /// The key.
        key: &'static str,
        /// The parser's refusal.
        #[source]
        source: url::ParseError,
    },
    /// A URL of the wrong shape.
    #[error("`{key}` {reason}")]
    UrlShape {
        /// The key.
        key: &'static str,
        /// What is wrong with it.
        reason: &'static str,
    },
    /// A duration that must not be zero.
    #[error("`{key}` must be more than zero")]
    Zero {
        /// The key.
        key: &'static str,
    },
    /// A limit on one call to the CDR that the limit on a request cuts off.
    #[error(
        "`cdr.timeout` must be less than {limit} seconds, after which the viewer ends a request"
    )]
    CdrTimeout {
        /// The limit on a request, in seconds.
        limit: u64,
    },
    /// A purpose of use that is empty or holds a character no code has.
    #[error("`cdr.purpose_of_use` is no code: it is empty or holds a space or a control character")]
    Purpose,
    /// A time zone the bundled IANA database does not hold.
    #[error("`site.time_zone` names no time zone of the IANA database")]
    TimeZone,
    /// A territory the ISO 3166-1 code set does not hold.
    #[error("`site.territory` names no ISO 3166-1 country code")]
    Territory,
    /// `[cdr.tls]` names material that does not read or is refused.
    #[error("`cdr.tls` is refused")]
    Tls {
        /// The refusal, which never quotes the material.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// Neither `[oidc]` nor `sign_in.basic` lets anyone sign in.
    #[error("no one can sign in: set `[oidc]`, `sign_in.basic = true`, or both")]
    NoSignIn,
    /// `[sign_in.demo_account]` shows an account no visitor can use.
    #[error("`sign_in.demo_account` {reason}")]
    DemoAccount {
        /// What is wrong with it.
        reason: &'static str,
    },
    /// The client of the CDR could not be built.
    #[error("the client of the CDR could not be built")]
    Client(#[source] crate::cdr::CdrError),
    /// The OpenID Provider could not be read at start.
    #[error("the OpenID Provider could not be read")]
    Provider(#[source] Box<ferrohealth_session::config::ConfigError>),
    /// `[terminology]` is refused.
    #[error("the terminology server's configuration is refused")]
    Terminology(#[source] Box<ferrobridge_term::error::Error>),
    /// `[launch]` is refused.
    #[error("the SMART launch configuration is refused")]
    Launch(#[from] crate::launch::LaunchConfigError),
    /// The runtime the provider is read on could not start.
    #[error("the start-up runtime could not be built")]
    Runtime(#[source] std::io::Error),
    /// The framework refused the app or its `APP_*`, `SERVER_*` or `LOG_*`
    /// variables.
    #[error("the viewer could not be built")]
    App(#[source] Box<laravel::foundation::StartupError>),
    /// The log could not start.
    #[error("the viewer has no log")]
    Log(#[source] crate::log::LogError),
}

impl From<ferrohealth_config::error::ConfigError> for Error {
    fn from(error: ferrohealth_config::error::ConfigError) -> Self {
        Self::Load(Box::new(error))
    }
}

impl From<ferrohealth_session::config::ConfigError> for Error {
    fn from(error: ferrohealth_session::config::ConfigError) -> Self {
        Self::Session(Box::new(error))
    }
}
