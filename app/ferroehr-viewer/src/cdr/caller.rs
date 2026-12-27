// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who the signed-in user is to the CDR, and the composer they write as.
//!
//! The CDR holds the composer of a professional's composition to their own
//! `PERSON`, so it is named as the CDR knows them and never by the name in
//! their token. FerroEHR answers that party at `GET {extensions}access/
//! caller`, and none for a login it knows no `PERSON` of. No openEHR
//! specification governs who may name whom as composer: our own design.

use http::{Method, StatusCode};
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_its::rest::client::Request;
use openehr_rm::v1_2::common::generic::party_identified::{PartyIdentified, PartyIdentifiedData};
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use serde::Deserialize;

use crate::cdr::compose::{FlatDocument, FlatValue};
use crate::cdr::{Cdr, CdrError, Credential, decode};
use crate::views::user::User;

/// What the caller route answers.
#[derive(Deserialize)]
struct Known {
    /// The party of the caller, `None` for a login alone.
    party: Option<PartyProxy>,
}

impl Cdr {
    /// Reads the party the user of `credential` is to the CDR, the one it
    /// records as the committer of what they write
    /// (`GET {extensions}access/caller`), `None` for one it knows by their
    /// login alone.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn known(&self, credential: &Credential) -> Result<Option<PartyProxy>, CdrError> {
        let request = Request::new(Method::GET, String::from("/access/caller"));
        let answer = self
            .answer(&self.extensions, request, credential, StatusCode::OK)
            .await?;
        let known: Known = decode(&answer)?;
        Ok(known.party)
    }

    /// Reads whom the user of `credential` writes a composition as ([`named`] of
    /// [`Cdr::known`]).
    ///
    /// # Errors
    /// Returns the errors of [`Cdr::known`].
    pub async fn caller(
        &self,
        credential: &Credential,
    ) -> Result<Option<PartyIdentifiedData>, CdrError> {
        Ok(self.known(credential).await?.and_then(named))
    }
}

/// The professional `party` names, `None` for the record's own person and their
/// representative.
#[must_use]
pub fn named(party: PartyProxy) -> Option<PartyIdentifiedData> {
    match party {
        PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(party)) => Some(party),
        _ => None,
    }
}

/// The composer a user writes as: the party `known` to the CDR, else one by
/// the name of `user`; `None` when neither has one.
#[must_use]
pub fn composer(
    known: Option<PartyIdentifiedData>,
    user: Option<&User>,
) -> Option<PartyIdentifiedData> {
    known.or_else(|| {
        let name = user?.name.clone()?;
        Some(PartyIdentifiedData {
            external_ref: None,
            name: Some(name),
            identifiers: None,
        })
    })
}

/// The FLAT keys of `composer` in a document whose root is `root`.
///
/// NOTE: Simplified Formats `master06`, "Composer", has keys for a name alone, and `master05`,
/// `PARTY_IDENTIFIED`, for the reference and the identifiers beside it.
#[must_use]
pub fn composer_keys(root: &str, composer: &PartyIdentifiedData) -> FlatDocument {
    let mut keys = FlatDocument::new();
    let mut write = |key: String, text: Option<&str>| {
        if let Some(text) = text {
            keys.insert(key, FlatValue::Text(text.to_owned()));
        }
    };
    let Some(identifiers) = &composer.identifiers else {
        write(String::from("ctx/composer_name"), composer.name.as_deref());
        return keys;
    };
    write(format!("{root}/composer|name"), composer.name.as_deref());
    if let Some(reference) = &composer.external_ref
        && let ObjectId::HierObjectId(id) = &reference.id
    {
        write(format!("{root}/composer|id"), Some(id.value()));
        write(
            format!("{root}/composer|id_namespace"),
            Some(&reference.namespace),
        );
    }
    for (index, identifier) in identifiers.iter().enumerate() {
        let key = |part: &str| format!("{root}/composer/_identifier:{index}|{part}");
        write(key("id"), Some(&identifier.id));
        write(key("issuer"), identifier.issuer.as_deref());
        write(key("assigner"), identifier.assigner.as_deref());
        write(key("type"), identifier.r#type.as_deref());
    }
    keys
}
