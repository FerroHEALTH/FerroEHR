// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What one object gives access to: the content of a line of the journal.
//!
//! A line states what is in force after an act and not what the act was, so the
//! newest line of an object is all a replay needs, and doing it twice changes
//! nothing. Of a person it holds what an access hangs on and nothing else (GDPR
//! Art. 5(1)(c)). No openEHR spec governs a restore: our own design (#8361).

#![expect(
    clippy::disallowed_types,
    reason = "the stored canonical party body a line is read from and laid over (#8361)"
)]

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::party_binding::BindingMapping;
use crate::party_binding::derive::{Facts, container};
use crate::storage::error::StorageError;
use crate::versioning::Kind;

/// The object of a line that withdraws nothing: the first of a journal, and the one
/// that takes the newest place when the last act is too old to be kept.
pub const EMPTY: Uuid = Uuid::max();
/// The object of the access policy, which is one for the whole store.
pub const POLICY: Uuid = Uuid::nil();

/// The sealed part of a line.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sealed {
    /// The EHR, the document or the party, [`POLICY`] or [`EMPTY`].
    pub object: Uuid,
    /// What it gives access to.
    pub state: State,
}

impl std::fmt::Debug for Sealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.state.name())
    }
}

/// What has to be in force again.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum State {
    /// The line withdraws nothing.
    Empty,
    /// The access policy changed; which one was in force is for a person to say.
    Policy,
    /// The object was erased. Of an EHR a line of v6.0.0-rc21 or earlier says no more, so
    /// nobody can tell from it whether a document had moved on to another person.
    Erased,
    /// An EHR was erased, without the documents that had moved on to another person's.
    EhrErased {
        /// Where each of those went (#8711).
        moved_on: Vec<MovedOn>,
    },
    /// The content of a document was erased with the EHR it was moved to (#8711).
    DocumentErased,
    /// What an EHR gives access to.
    Ehr(EhrAccess),
    /// What a party or a relationship gives access to.
    Party(PartyAccess),
}

impl State {
    /// The word a plan names the line by.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Policy => "access_policy",
            Self::Erased | Self::EhrErased { .. } => "erased",
            Self::DocumentErased => "document_erased",
            Self::Ehr(_) => "ehr",
            Self::Party(_) => "party",
        }
    }

    /// Whether the line says that the object is gone as a whole.
    #[must_use]
    pub const fn is_erased(&self) -> bool {
        matches!(self, Self::Erased | Self::EhrErased { .. })
    }

    /// The documents that had moved on out of the erased EHR.
    #[must_use]
    pub fn moved_on(&self) -> &[MovedOn] {
        match self {
            Self::EhrErased { moved_on } => moved_on,
            _ => &[],
        }
    }
}

/// A document that a move took out of an EHR: it is another person's, and a backup from
/// before the move has it in the first one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(deny_unknown_fields)]
pub struct MovedOn {
    /// The document in the EHR it left.
    pub document: Uuid,
    /// The EHR it is in since.
    pub to: Uuid,
    /// The version it became there.
    pub became: String,
}

/// A document that left an EHR which is still there, as the line of that EHR names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovedOut {
    /// The document in the EHR it left.
    pub document: Uuid,
    /// The EHR it went to; `None` once that one is erased.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Uuid>,
    /// The version it became there; `None` with [`Self::to`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub became: Option<String>,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Renders each type by its name alone: what it holds says who a person is and what they
/// chose, which no log line may carry.
macro_rules! redacted {
    ($($held:ident),+) => {
        $(impl std::fmt::Debug for $held {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($held)).finish_non_exhaustive()
            }
        })+
    };
}

redacted!(
    EhrAccess,
    Restriction,
    Hold,
    PartyAccess,
    PartyContent,
    PersonAccess,
    Bound
);

/// Who may use an EHR, and for what.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EhrAccess {
    /// When the EHR was made: another one under the same id is another record.
    pub created: jiff::Timestamp,
    /// The register of its restrictions (GDPR Art. 18).
    pub restrictions: Vec<Restriction>,
    /// The holds that keep a document from the person and have not run out (Regulation
    /// (EU) 2025/327 Art. 3(3)).
    pub holds: Vec<Hold>,
    /// Whether an objection to research stands (GDPR Art. 21(6)).
    pub objects: bool,
    /// The ground that objection was overridden on.
    pub overridden: Option<String>,
    /// `EHR_STATUS.is_queryable` (RM ehr master04 §EHR Status).
    pub is_queryable: bool,
    /// `EHR_STATUS.is_modifiable`.
    pub is_modifiable: bool,
    /// The canonical text of `EHR_STATUS.subject`, a `PARTY_SELF`, once a version
    /// changed whom it names; `None` while the first one stands, which ties the EHR to
    /// nobody here.
    pub subject: Option<String>,
    /// The canonical text of `EHR_ACCESS.settings`; `None` for none.
    pub settings: Option<String>,
    /// The documents that were moved out of it and are in another EHR now (#8908).
    ///
    /// So is one that a restore brought back, until somebody moves it again or says that it
    /// belongs there. A line of v6.0.0-rc23 or earlier has none, which says nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved: Vec<MovedOut>,
}

/// One request to restrict processing.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Restriction {
    /// Its id in the register.
    pub id: Uuid,
    /// The restricted object; `None` for the whole EHR.
    pub object: Option<Uuid>,
    /// The ground, a word of a fixed set.
    pub ground: String,
    /// When it was asked for.
    pub requested_at: jiff::Timestamp,
    /// When it was lifted; `None` while it is in force.
    pub lifted_at: Option<jiff::Timestamp>,
}

/// One hold on the person's own access to a document.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hold {
    /// Its id in the register.
    pub id: Uuid,
    /// The document.
    pub object: Uuid,
    /// When it was placed.
    pub withheld_at: jiff::Timestamp,
    /// When it ends by itself.
    pub withheld_until: jiff::Timestamp,
    /// When a professional released it; `None` while it is in force.
    pub released_at: Option<jiff::Timestamp>,
}

/// What a party or a relationship gives access to.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartyAccess {
    /// When its first version was committed: another one under the same id is
    /// another party.
    pub created: jiff::Timestamp,
    /// Its `version_lifecycle_state` code (RM common master06 §Version Lifecycle).
    pub lifecycle_state: String,
    /// What its content says; `None` for a deletion.
    pub content: Option<PartyContent>,
}

/// The part of a party's content an access hangs on.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum PartyContent {
    /// Of a `PERSON`.
    Person(PersonAccess),
    /// Of any other: its canonical text without what [`left_out`] names.
    Other(String),
}

/// What of a `PERSON` an access hangs on.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonAccess {
    /// The template, which says where the identifiers stand.
    pub template: Option<String>,
    /// The identifiers it is known by.
    pub bound: BTreeSet<Bound>,
    /// The `ROLE`s it plays.
    pub roles: BTreeSet<Uuid>,
    /// The canonical text of each inline relationship that carries an access.
    pub relationships: BTreeSet<String>,
}

/// One identifier that binds a login, a client, a patient or a record.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bound {
    /// What it is read as: `key`, `user_name`, `external_id`, `client`, `patient`
    /// or `subject`.
    pub selector: String,
    /// `DV_IDENTIFIER.issuer`.
    pub issuer: String,
    /// `DV_IDENTIFIER.id`.
    pub id: String,
}

/// The attributes of a party of `class`, which is no `PERSON`, that its line leaves
/// out and a replay leaves as the backup has them.
///
/// The root `uid` names the version,
/// and no access hangs on the others (RM demographic master02 §Party Identification).
/// The `identities` of an actor stay in, since they can hold a client's id.
#[must_use]
pub fn left_out(class: &str) -> &'static [&'static str] {
    match class {
        "ROLE" => &["uid", "contacts", "details", "identities"],
        _ => &["uid", "contacts"],
    }
}

impl PartyContent {
    /// Of a party of `kind` with the canonical `body`, as `mapping` reads it.
    ///
    /// # Errors
    /// [`StorageError::BodyDecode`]: the content does not serialise.
    pub(crate) fn of(
        kind: Kind,
        body: &Value,
        mapping: &BindingMapping,
    ) -> Result<Self, StorageError> {
        if kind == Kind::Person {
            return PersonAccess::of(body, mapping).map(Self::Person);
        }
        let mut kept = body.clone();
        if let Some(attributes) = kept.as_object_mut() {
            attributes.retain(|name, _| !left_out(kind.as_str()).contains(&name.as_str()));
        }
        serde_json::to_string(&kept)
            .map(Self::Other)
            .map_err(StorageError::body_decode)
    }

    /// Lays it over `body`, the content of the same party in a restored store.
    ///
    /// # Errors
    /// [`StorageError::BodyDecode`]: a text of the line does not read.
    pub(crate) fn lay_over(
        &self,
        kind: Kind,
        body: &mut Value,
        mapping: &BindingMapping,
    ) -> Result<(), StorageError> {
        match self {
            Self::Person(person) => person.lay_over(body, mapping),
            Self::Other(kept) => {
                let mut kept: Value =
                    serde_json::from_str(kept).map_err(StorageError::body_decode)?;
                if let (Some(attributes), Some(held)) = (kept.as_object_mut(), body.as_object()) {
                    for name in left_out(kind.as_str()) {
                        if let Some(stays) = held.get(*name) {
                            attributes.insert((*name).to_owned(), stays.clone());
                        }
                    }
                }
                *body = kept;
                Ok(())
            }
        }
    }

    /// Whether `held`, the content of a store, gives nothing this one does not. A
    /// `PERSON` may hold fewer logins and roles: what they were given since the backup is
    /// lost with everything else of that time. Their relationships, and all of any other
    /// party, have to be as the line says.
    #[must_use]
    pub fn allows(&self, held: &Self) -> bool {
        match (self, held) {
            (Self::Person(line), Self::Person(held)) => {
                line.template == held.template
                    && held.bound.is_subset(&line.bound)
                    && held.roles.is_subset(&line.roles)
                    && held.relationships == line.relationships
            }
            (Self::Other(line), Self::Other(held)) => same(line, held),
            _ => false,
        }
    }
}

/// Whether two canonical texts say the same.
#[must_use]
pub fn same(one: &str, other: &str) -> bool {
    let read = serde_json::from_str::<Value>;
    one == other || matches!((read(one), read(other)), (Ok(one), Ok(other)) if one == other)
}

/// Whether the inline relationship `one` of a `PERSON` carries an access: a care
/// relationship, a membership, or whom a client acts for.
fn carries_access(one: &Value, mapping: &BindingMapping) -> bool {
    let alone = serde_json::json!({ "relationships": [one] });
    let read = Facts::of(Kind::Person, &alone, mapping).grants;
    read.provider.is_some() || !read.facts.is_empty() || !read.unread.is_empty()
}

impl PersonAccess {
    fn of(body: &Value, mapping: &BindingMapping) -> Result<Self, StorageError> {
        let facts = Facts::of(Kind::Person, body, mapping);
        let named = |selector: &str, issuer: String, id: String| Bound {
            selector: selector.to_owned(),
            issuer,
            id,
        };
        let logins = facts.identifiers.into_iter();
        let patients = facts.patient_identifiers.into_iter();
        let clients = facts.grants.clients.into_iter();
        let subjects = facts.grants.subjects.into_iter();
        let bound = logins
            .map(|(selector, one)| named(selector, one.issuer, one.id))
            .chain(patients.map(|one| named("patient", one.issuer, one.id)))
            .chain(clients.map(|(issuer, id)| named("client", issuer, id)))
            .chain(subjects.map(|one| named("subject", one.subject.namespace, one.subject.id)))
            .collect();
        let relationships = items(body, "relationships")
            .filter(|one| carries_access(one, mapping))
            .map(serde_json::to_string)
            .collect::<Result<_, _>>()
            .map_err(StorageError::body_decode)?;
        Ok(Self {
            template: facts.template,
            bound,
            roles: facts.roles.into_iter().collect(),
            relationships,
        })
    }

    /// Takes out of `body` what this one does not name. An identifier that was
    /// changed is changed where it stands, so a template that asks for one is met.
    fn lay_over(&self, body: &mut Value, mapping: &BindingMapping) -> Result<(), StorageError> {
        let held = Self::of(body, mapping)?;
        let mut change = Change {
            stay: &self.bound,
            gone: held.bound.difference(&self.bound).collect(),
            new: self.bound.difference(&held.bound).collect(),
        };
        for attribute in ["details", "identities"] {
            if let Some(part) = body.get_mut(attribute) {
                change.within(part);
            }
        }
        retain(body, "roles", |role| {
            role.pointer("/id/value")
                .and_then(Value::as_str)
                .and_then(container)
                .is_some_and(|role| self.roles.contains(&role))
        });
        retain(body, "relationships", |one| !carries_access(one, mapping));
        if !self.relationships.is_empty() {
            let carried = self
                .relationships
                .iter()
                .map(|one| serde_json::from_str::<Value>(one))
                .collect::<Result<Vec<_>, _>>()
                .map_err(StorageError::body_decode)?;
            if let Some(attributes) = body.as_object_mut() {
                let all = attributes
                    .entry("relationships")
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Some(all) = all.as_array_mut() {
                    all.extend(carried);
                }
            }
        }
        Ok(())
    }
}

fn items<'a>(body: &'a Value, attribute: &str) -> impl Iterator<Item = &'a Value> {
    body.get(attribute)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// Keeps those of the list `attribute` of `body` that `keep`, and no empty list.
fn retain(body: &mut Value, attribute: &str, keep: impl Fn(&Value) -> bool) {
    let Some(attributes) = body.as_object_mut() else {
        return;
    };
    let Some(all) = attributes.get_mut(attribute).and_then(Value::as_array_mut) else {
        return;
    };
    all.retain(keep);
    if all.is_empty() {
        attributes.remove(attribute);
    }
}

/// The identifiers a replay changes in a `PERSON`.
struct Change<'a> {
    stay: &'a BTreeSet<Bound>,
    gone: Vec<&'a Bound>,
    new: BTreeSet<&'a Bound>,
}

impl Change<'_> {
    /// Changes or takes out each `ELEMENT` in `node` whose identifier is bound no more.
    fn within(&mut self, node: &mut Value) {
        match node {
            Value::Array(all) => {
                all.retain_mut(|one| self.stays(one));
                for one in all {
                    self.within(one);
                }
            }
            Value::Object(attributes) => {
                for (_, one) in attributes.iter_mut() {
                    self.within(one);
                }
            }
            _ => {}
        }
    }

    /// Whether `element` stays, with another id where its own was changed.
    fn stays(&mut self, element: &mut Value) -> bool {
        let Some(identifier) = element.get_mut("value") else {
            return true;
        };
        let named = |name: &str| identifier.get(name).and_then(Value::as_str);
        if named("_type") != Some("DV_IDENTIFIER") {
            return true;
        }
        let (Some(issuer), Some(id)) = (named("issuer"), named("id")) else {
            return true;
        };
        let is = |one: &Bound| one.issuer == issuer && one.id == id;
        if self.stay.iter().any(is) {
            return true;
        }
        let read_as: Vec<&str> = self
            .gone
            .iter()
            .filter(|one| is(one))
            .map(|one| one.selector.as_str())
            .collect();
        if read_as.is_empty() {
            return true;
        }
        let instead = self
            .new
            .iter()
            .find(|new| new.issuer == issuer && read_as.contains(&new.selector.as_str()))
            .map(|new| (new.issuer.clone(), new.id.clone()));
        let Some((issuer, id)) = instead else {
            return false;
        };
        // One element can be read by several selectors, which all get the new id.
        self.new
            .retain(|new| (&new.issuer, &new.id) != (&issuer, &id));
        if let Some(slot) = identifier.get_mut("id") {
            *slot = Value::String(id);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::party_binding::policy_mark::{CLIENT_ID, TERMINOLOGY};

    const ISSUER: &str = "https://idp.example";
    const ROLE: &str = "0190b6b0-0000-7000-8000-000000000001";
    const OTHER: &str = "0190b6b0-0000-7000-8000-000000000002";

    fn client(id: &str) -> Value {
        json!({ "_type": "ELEMENT", "archetype_node_id": "at0001",
            "name": { "_type": "DV_CODED_TEXT", "value": CLIENT_ID, "defining_code": {
                "terminology_id": { "value": TERMINOLOGY }, "code_string": CLIENT_ID } },
            "value": { "_type": "DV_IDENTIFIER", "issuer": ISSUER, "id": id, "type": CLIENT_ID } })
    }

    fn person(clients: &[&str], roles: &[&str]) -> Value {
        let born = json!({ "_type": "ELEMENT", "name": { "value": "Born" },
            "value": { "_type": "DV_DATE", "value": "1970-01-01" } });
        let clients: Vec<Value> = clients.iter().map(|id| client(id)).collect();
        let roles: Vec<Value> = roles
            .iter()
            .map(|id| json!({ "id": { "value": id } }))
            .collect();
        json!({ "_type": "PERSON", "name": { "value": "Dr Nobody" },
            "details": { "items": [born] },
            "identities": [{ "details": { "items": clients } }],
            "roles": roles })
    }

    fn access(body: &Value) -> PartyContent {
        PartyContent::of(Kind::Person, body, &BindingMapping::default()).expect("it reads")
    }

    fn laid(line: &Value, body: &Value) -> Value {
        let mut body = body.clone();
        access(line)
            .lay_over(Kind::Person, &mut body, &BindingMapping::default())
            .expect("laid over");
        assert!(access(line).allows(&access(&body)));
        body
    }

    #[test]
    fn a_line_of_a_person_holds_what_an_access_hangs_on_and_nothing_else() {
        let text = serde_json::to_string(&access(&person(&["a"], &[ROLE]))).expect("text");
        assert!(text.contains(ROLE) && text.contains(ISSUER), "{text}");
        for private in ["Nobody", "1970", "Born"] {
            assert!(!text.contains(private), "{text}");
        }
    }

    #[test]
    fn a_changed_identifier_is_changed_where_it_stands() {
        let held = laid(&person(&["new"], &[ROLE]), &person(&["old"], &[ROLE]));
        assert_eq!(held, person(&["new"], &[ROLE]));
    }

    #[test]
    fn what_is_not_named_goes_and_what_was_given_since_does_not_come() {
        let held = laid(
            &person(&["a"], &[ROLE, OTHER]),
            &person(&["a", "b"], &[ROLE]),
        );
        assert_eq!(held, person(&["a"], &[ROLE]));
        let held = laid(&person(&["a"], &[]), &person(&["a"], &[ROLE]));
        assert_eq!(held.get("roles"), None, "no empty list stays");
    }

    #[test]
    fn more_than_the_line_names_is_not_allowed() {
        let line = access(&person(&["a"], &[ROLE]));
        assert!(line.allows(&access(&person(&["a"], &[]))));
        assert!(!line.allows(&access(&person(&["a", "b"], &[ROLE]))));
        assert!(!line.allows(&access(&person(&["a"], &[OTHER]))));
    }
}
