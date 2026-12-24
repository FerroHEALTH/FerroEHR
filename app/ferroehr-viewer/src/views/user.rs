// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The signed-in user as every page shows them: a name, never a credential
//! or a scope list.

use std::fmt::Write as _;
use std::future::ready;
use std::net::IpAddr;

use axum::extract::FromRequestParts;
use ferrohealth_session::record::{self, Held};
use hmac::{Hmac, KeyInit as _, Mac as _};
use http::request::Parts;
use laravel::prelude::*;
use serde::Serialize;
use sha2::Sha256;

use crate::cdr::Credential;
use crate::cdr::posture::Whose;

/// How the user signed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Via {
    /// At the OpenID Provider, FerroSMART.
    Provider,
    /// With a CDR account's user name and password.
    Account,
}

/// The mark of the user `id` who signed in `via`, in hexadecimal: an
/// HMAC-SHA-256 (RFC 2104) under the application's key, which every copy of
/// the viewer holds. `None` without a key.
fn key(via: Via, id: &str) -> Option<String> {
    let secret = laravel::config().app.key.clone()?;
    let way = match via {
        Via::Provider => "provider",
        Via::Account => "account",
    };
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).ok()?;
    // The label keeps the mark apart from everything else the key seals.
    for part in ["ferroehr-viewer user mark", way, id] {
        mac.update(part.as_bytes());
        mac.update(&[0]);
    }
    let digest = mac.finalize().into_bytes();
    Some(digest.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    }))
}

/// The signed-in user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct User {
    /// The name the provider gave, or the CDR account's user name.
    pub name: Option<String>,
    /// How they signed in.
    pub via: Via,
    /// A mark that is the same for the same user in every copy of the viewer
    /// and says nothing of who that is, so a page left behind in a browser is
    /// given back to nobody else.
    pub key: Option<String>,
}

impl User {
    /// The user of a live session, `None` for any other.
    #[must_use]
    pub fn of(held: &Held) -> Option<Self> {
        let Held::SignedIn(session) = held else {
            return None;
        };
        let (via, id) = match session.credential() {
            record::Credential::Bearer(_) => (Via::Provider, session.subject()),
            record::Credential::Basic { username, .. } => (Via::Account, Some(username.as_str())),
        };
        Some(Self {
            name: session.operator().map(str::to_owned),
            via,
            key: id.and_then(|id| key(via, id)),
        })
    }
}

/// The credential of a live session used from `address`, `None` for any other.
#[must_use]
pub fn credential(held: &Held, address: IpAddr) -> Option<Credential> {
    match held {
        Held::SignedIn(session) => Some(match session.credential() {
            record::Credential::Bearer(token) => Credential::bearer(token.clone(), address),
            record::Credential::Basic { username, password } => {
                Credential::basic(username.clone(), password.clone(), address)
            }
        }),
        Held::TokenExpired | Held::Ended | Held::Absent => None,
    }
}

/// Whose session `held` is, `None` for one that is not live or names nobody.
#[must_use]
pub fn whose(held: &Held) -> Option<Whose> {
    let Held::SignedIn(session) = held else {
        return None;
    };
    Some(Whose {
        subject: session.subject().or_else(|| session.operator())?.to_owned(),
        since: session.signed_in_at(),
    })
}

/// The signed-in user's credential with what they declare, which every
/// handler that calls the CDR takes as an extractor.
///
/// The gate in front of the signed-in pages
/// ([`crate::http::middleware::signed_in`]) puts it in the request; a
/// request without one answers `401`.
#[derive(Debug)]
pub struct Signed(pub Credential);

impl<S: Send + Sync> FromRequestParts<S> for Signed {
    type Rejection = laravel::Error;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = laravel::Result<Self>> + Send {
        ready(
            parts
                .extensions
                .get::<Credential>()
                .cloned()
                .map(Self)
                .or_abort(401),
        )
    }
}
