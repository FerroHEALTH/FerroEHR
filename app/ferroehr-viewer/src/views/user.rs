// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The signed-in user as every page shows them: a name, never a credential
//! or a scope list.

use std::fmt::Write as _;
use std::future::ready;
use std::sync::LazyLock;

use axum::extract::FromRequestParts;
use ferrohealth_session::record::{self, Held};
use http::request::Parts;
use laravel::prelude::*;
use serde::Serialize;
use sha2::{Digest as _, Sha256};

use crate::cdr::Credential;

/// How the user signed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Via {
    /// At the OpenID Provider, FerroSMART.
    Provider,
    /// With a CDR account's user name and password.
    Account,
}

/// What [`key`] digests before a user, made anew at each start, as the
/// sessions are.
static SALT: LazyLock<String> = LazyLock::new(|| laravel::str::random(64));

/// The mark of the user `id` who signed in `via`, in hexadecimal.
fn key(via: Via, id: &str) -> String {
    let way = match via {
        Via::Provider => "provider",
        Via::Account => "account",
    };
    let digest = Sha256::new()
        .chain_update(SALT.as_bytes())
        .chain_update(way)
        .chain_update([0_u8])
        .chain_update(id)
        .finalize();
    digest.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

/// The signed-in user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct User {
    /// The name the provider gave, or the CDR account's user name.
    pub name: Option<String>,
    /// How they signed in.
    pub via: Via,
    /// A mark that is the same for the same user as long as this process
    /// lives, and says nothing of who that is, so a page left behind in a
    /// browser is given back to nobody else.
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
            key: id.map(|id| key(via, id)),
        })
    }
}

/// The credential of a live session, `None` for any other.
#[must_use]
pub fn credential(held: &Held) -> Option<Credential> {
    match held {
        Held::SignedIn(session) => Some(match session.credential() {
            record::Credential::Bearer(token) => Credential::bearer(token.clone()),
            record::Credential::Basic { username, password } => {
                Credential::basic(username.clone(), password.clone())
            }
        }),
        Held::TokenExpired | Held::Ended | Held::Absent => None,
    }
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
