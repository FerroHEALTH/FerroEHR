// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The props every page shares, and the Inertia settings that keep a page's
//! data out of the browser's history.

use ferrohealth_session::record::Held;
use ferrohealth_session::sessions::Sessions;
use laravel::inertia::{self, Props, props};
use laravel::prelude::*;

use crate::cdr::{Cdr, Credential, Profile};
use crate::config::Site;
use crate::http::middleware::readable_record::ehr_of;
use crate::manufacturer::MANUFACTURER;
use crate::preferences::{Locale, Preferences};
use crate::views::justification::Holding;
use crate::views::user::{User, credential};

/// The session key of the notice a page shows once, such as an expired form.
pub const NOTICE: &str = "notice";

/// What the session has left, for the page's session watch.
#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionReport {
    /// The seconds before the idle or the absolute lifetime ends, whichever is first.
    pub seconds_left: u32,
}

/// This build of the viewer, as the frame and Help name it.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct Product {
    /// The release the viewer was built as.
    pub version: &'static str,
    /// The manufacturer's registered name, which the foot of every page names.
    pub manufacturer: &'static str,
}

/// Whether the CDR answers, as the top bar's pill shows it, read from its
/// public status document.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum CdrState {
    /// The CDR answered its status document.
    Up {
        /// The CDR's release.
        version: String,
        /// The band a `sandbox` deployment raises, `None` for any other.
        sandbox: Option<Sandbox>,
    },
    /// The CDR did not answer it.
    Down,
}

/// What the sandbox band states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sandbox {
    /// The production safeguards the CDR reports as open, `None` when the
    /// user may not read its full status document or it serves none.
    pub open: Option<usize>,
}

impl CdrState {
    /// The state `cdr` answers to the user holding `credential`; a failure
    /// is logged once, by its kind and status.
    pub async fn of(cdr: &Cdr, credential: &Credential) -> Self {
        match cdr.status().await {
            Ok(status) => {
                let sandbox = match status.deployment.profile {
                    Profile::Sandbox => Some(Sandbox {
                        open: Self::open(cdr, credential).await,
                    }),
                    Profile::Production => None,
                };
                Self::Up {
                    version: status.server_version,
                    sandbox,
                }
            }
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(kind = ?failure.kind, status = ?failure.status, "the CDR's status did not read");
                Self::Down
            }
        }
    }

    /// The count of open safeguards the full status document names.
    async fn open(cdr: &Cdr, credential: &Credential) -> Option<usize> {
        // NOTE: no specification governs this: our own design; a management surface that is
        // off or refuses the user leaves the count legitimately unknown, and the band says so.
        match cdr.full_status(credential).await {
            Ok(full) => Some(full.deployment.gaps.len()),
            Err(error) => {
                let failure = error.failure();
                tracing::debug!(kind = ?failure.kind, status = ?failure.status, "the CDR's full status did not read");
                None
            }
        }
    }
}

/// The viewer's Inertia middleware.
#[derive(Debug, Clone)]
pub struct HandleInertiaRequests {
    /// What the frame names.
    pub site: Site,
    /// The CDR whose state the top bar shows.
    pub cdr: Cdr,
    /// The SMART apps a record offers to launch.
    pub launch: Vec<crate::launch::Offer>,
    /// The sessions, which hold the reason stated for a record.
    pub sessions: Sessions,
}

impl inertia::Middleware for HandleInertiaRequests {
    fn share(&self, request: &Request) -> impl Future<Output = laravel::Result<Props>> + Send {
        let held = request.extension::<Held>();
        let left = match held {
            Some(Held::SignedIn(session)) => Some(session.left()),
            _ => None,
        };
        let signed = held.and_then(credential);
        let locale = Locale::of(request);
        let preferences = Preferences::of(request);
        let site = self.site.clone();
        let user = held.and_then(User::of);
        let notice = request
            .session()
            .ok()
            .and_then(|session| session.get::<String>(NOTICE));
        let request_id = request.id().map(str::to_owned);
        let cdr = self.cdr.clone();
        let launch = self.launch.clone();
        let stated = ehr_of(request.uri().path()).and_then(|ehr_id| {
            self.sessions
                .justification(request.headers(), &ehr_id.to_string())
                .ok()
                .flatten()
                .map(|held| Holding {
                    purpose: held.purpose().to_owned(),
                    ends: held.ends_at(),
                })
        });
        async move {
            // NOTE: no specification governs this: our own design; only a page behind a live
            // session reads the CDR's state, so a page without one makes no call to the CDR.
            let (state, reach) = match signed {
                Some(credential) => {
                    let (state, reach) = futures::join!(
                        CdrState::of(&cdr, &credential),
                        cdr.known_reach(&credential),
                    );
                    (Some(state), reach)
                }
                None => (None, None),
            };
            Ok(props! {
                locale => locale,
                preferences => preferences,
                product => Product {
                    version: env!("CARGO_PKG_VERSION"),
                    manufacturer: MANUFACTURER.name,
                },
                site => site,
                user => user,
                session => left.map(|left| SessionReport { seconds_left: left.idle.min(left.absolute) }),
                notice => notice,
                requestId => request_id,
                cdr => state,
                reach => reach,
                launchApps => launch,
                justification => stated,
            })
        }
    }

    // NOTE: laravel-rust 0.4 inertia.md, "History encryption": a page's props reach the
    // browser's history encrypted, and the sign-out clears the key.
    fn configure(&self, config: inertia::Config) -> inertia::Config {
        config.encrypt_history(true)
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}
