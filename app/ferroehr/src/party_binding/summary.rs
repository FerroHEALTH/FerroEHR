// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a list says of a party so that no two rows read alike: what kind of
//! party it is, its own name, what identifies it and what it grants.
//!
//! RM demographic `PARTY.type()` is "Type of party ... Role name, e.g.
//! general practitioner", "Taken from inherited `name` attribute", and
//! `PARTY.identities` holds the names of the party. So a party's `name`
//! attribute is told as its type and only its identities give it a name
//! ([`super::name`]). Which identifiers sign a person in is the mapping's:
//! the binding key and the SCIM user name of `[authz.party_binding]`. No
//! openEHR spec governs a list of parties: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the stored canonical party body \
              the summary is read from"
)]

use std::fmt;

use serde_json::Value;
use uuid::Uuid;

use super::BindingMapping;
use super::card::{self, Untold};
use super::derive::container;
use super::grants::derive::{GrantFacts, walk};
use super::grants::operation::Operation;
use super::name;
use crate::versioning::Kind;

/// One identifier a party's `details` hold (RM `DV_IDENTIFIER`).
#[derive(Clone, PartialEq, Eq)]
pub struct PartyIdentifier {
    /// Who issued it.
    pub issuer: Option<String>,
    /// Its type.
    pub r#type: Option<String>,
    /// The identifier.
    pub id: String,
    /// Whether it signs the party in or names it as a client, and so is no
    /// identifier of a person as a patient.
    pub account: bool,
}

impl fmt::Debug for PartyIdentifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PartyIdentifier")
            .field("account", &self.account)
            .finish_non_exhaustive()
    }
}

/// What a list says of one party.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PartySummary {
    /// The type of party, the text of its `name` (RM `PARTY.type()`).
    pub r#type: Option<String>,
    /// The name its identities hold.
    pub name: Option<String>,
    /// Why the name is absent, when the identities hold one.
    pub untold: Option<Untold>,
    /// The parts of a name no text holds whole, in document order.
    pub name_parts: Vec<String>,
    /// Its identifiers, those that are an account first, each once.
    pub identifiers: Vec<PartyIdentifier>,
    /// The operations a `ROLE` grants, each once, in document order.
    pub grants: Vec<Operation>,
    /// The container of a `ROLE`'s performer.
    pub performer: Option<Uuid>,
    /// The containers of the roles an actor lists.
    pub roles: Vec<Uuid>,
    /// How many relationships the party itself holds.
    pub relationships: usize,
}

impl fmt::Debug for PartySummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PartySummary")
            .field("name", &self.name.is_some())
            .field("untold", &self.untold)
            .field("identifiers", &self.identifiers.len())
            .field("grants", &self.grants)
            .field("performer", &self.performer)
            .field("roles", &self.roles)
            .field("relationships", &self.relationships)
            .finish_non_exhaustive()
    }
}

/// The text at `pointer` of `node`, trimmed, when it is not empty.
fn text(node: &Value, pointer: &str) -> Option<String> {
    node.pointer(pointer)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

impl BindingMapping {
    /// What a list says of `body`, the stored text of a party of `kind`.
    ///
    /// # Errors
    /// The parse error when `body` is not JSON.
    pub fn party_summary(&self, kind: Kind, body: &str) -> Result<PartySummary, serde_json::Error> {
        let body: Value = serde_json::from_str(body)?;
        let (name, untold) = if kind == Kind::Person {
            let mapped = self
                .patient
                .as_ref()
                .map(|patient| (patient.template.as_str(), patient.card.as_ref()));
            let card = card::read(mapped, &self.legal, &body);
            (card.name, card.untold)
        } else {
            match name::of_identities(&body, &self.legal) {
                Ok(name) => (name, None),
                Err(untold) => (None, Some(untold)),
            }
        };
        let facts = GrantFacts::of(kind, &body);
        let mut grants = Vec::new();
        for held in &facts.capabilities {
            if let Some(operation) = Operation::of(&held.code)
                && !grants.contains(&operation)
            {
                grants.push(operation);
            }
        }
        let listed = |attribute: &str| body.get(attribute).and_then(Value::as_array);
        Ok(PartySummary {
            r#type: text(&body, "/name/value"),
            name,
            untold,
            name_parts: if untold == Some(Untold::Parts) {
                self.name_parts(&body)
            } else {
                Vec::new()
            },
            identifiers: self.party_identifiers(&body, &facts.clients),
            grants,
            performer: text(&body, "/performer/id/value").and_then(|id| container(&id)),
            roles: listed("roles")
                .into_iter()
                .flatten()
                .filter_map(|role| container(&text(role, "/id/value")?))
                .collect(),
            relationships: listed("relationships").map_or(0, Vec::len),
        })
    }

    /// The texts of the identity a party is shown under.
    fn name_parts(&self, body: &Value) -> Vec<String> {
        let identities = body.get("identities").and_then(Value::as_array);
        // NOTE: `None` here is a name of several identities, which `Untold::Several` tells.
        name::chosen(identities.into_iter().flatten(), &self.legal)
            .ok()
            .flatten()
            .map(name::held)
            .into_iter()
            .flatten()
            .map(str::to_owned)
            .collect()
    }

    /// The identifiers of `body`, each issuer and id once, an account first;
    /// `clients` are those that name it as a client.
    fn party_identifiers(
        &self,
        body: &Value,
        clients: &[(String, String)],
    ) -> Vec<PartyIdentifier> {
        let accounts = self.accounts(body);
        let mut held: Vec<PartyIdentifier> = Vec::new();
        let Some(details) = body.get("details") else {
            return held;
        };
        walk(details, &mut |node: &Value| {
            if node.get("_type").and_then(Value::as_str) != Some("DV_IDENTIFIER") {
                return;
            }
            let Some(id) = text(node, "/id") else {
                return;
            };
            let issuer = text(node, "/issuer");
            if held.iter().any(|one| one.issuer == issuer && one.id == id) {
                return;
            }
            let named = (issuer.clone().unwrap_or_default(), id.clone());
            held.push(PartyIdentifier {
                account: accounts.contains(&named) || clients.contains(&named),
                r#type: text(node, "/type"),
                issuer,
                id,
            });
        });
        held.sort_by_key(|one| !one.account);
        held
    }

    /// The identifiers that sign the `PERSON` `body` in, as `(issuer, id)`:
    /// none for a `PERSON` of the patient template, whose identifiers are a
    /// patient's whatever a login reads.
    fn accounts(&self, body: &Value) -> Vec<(String, String)> {
        let Some(template) = text(body, "/archetype_details/template_id/value") else {
            return Vec::new();
        };
        let template = crate::templates::identity::canonical_key(&template);
        if self
            .patient
            .as_ref()
            .is_some_and(|patient| patient.template == template)
        {
            return Vec::new();
        }
        self.persons
            .get(&template)
            .into_iter()
            .flat_map(|selectors| std::iter::once(&selectors.key).chain(&selectors.user_name))
            .flat_map(|selector| selector.identifiers(body))
            .map(|identifier| (identifier.issuer, identifier.id))
            .collect()
    }
}
