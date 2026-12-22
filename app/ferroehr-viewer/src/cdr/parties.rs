// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party list's reads: a page of the demographic store's parties, its
//! count, the names of the roles its parties hold and one party.
//!
//! The Demographic API publishes no collection read, so the page and its
//! count are the CDR's AQL over its demographic store (`POST {api}query/aql`
//! rooted at a party class, FerroEHR's extension of QUERY 1.1), newest commit
//! first. A role's name and one party are the Demographic API's
//! `GET /demographic/{kind}/{uid_based_id}`. Every query is assembled from
//! the constant clauses of this module and the search term is a query
//! parameter, so no user input reaches a query's text. The CDR writes every
//! read to its access log.

use std::collections::{BTreeMap, BTreeSet};

use http::Method;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_base::v1_3::base_types::identification::uid_based_id::UidBasedId;
use openehr_its::rest::client::Request;
use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::representation::element::Element;
use openehr_rm::v1_2::data_structures::representation::item::Item;
use openehr_rm::v1_2::data_types::basic::data_value::DataValue;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::demographic::contact::Contact;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_rm::v1_2::demographic::party_identity::PartyIdentity;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use uuid::Uuid;

use crate::cdr::query::like_literal;
use crate::cdr::{Cdr, CdrError, Credential};

/// The five concrete party classes of the RM demographic package.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartyKind {
    /// `PERSON`.
    Person,
    /// `ORGANISATION`.
    Organisation,
    /// `GROUP`.
    Group,
    /// `AGENT`.
    Agent,
    /// `ROLE`.
    Role,
}

impl PartyKind {
    /// The RM class, which is also an AQL root.
    #[must_use]
    pub fn class(self) -> &'static str {
        match self {
            Self::Person => "PERSON",
            Self::Organisation => "ORGANISATION",
            Self::Group => "GROUP",
            Self::Agent => "AGENT",
            Self::Role => "ROLE",
        }
    }

    /// The Demographic API's path segment of the class.
    #[must_use]
    pub fn segment(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Organisation => "organisation",
            Self::Group => "group",
            Self::Agent => "agent",
            Self::Role => "role",
        }
    }

    /// The kind of the RM class `class`, `None` for any other class.
    #[must_use]
    pub fn of_class(class: &str) -> Option<Self> {
        [
            Self::Person,
            Self::Organisation,
            Self::Group,
            Self::Agent,
            Self::Role,
        ]
        .into_iter()
        .find(|kind| kind.class() == class)
    }
}

/// The path of the text a party's identities hold, which a search compares.
const IDENTITY_TEXT: &str = "p/identities/details/items/value/value";

/// The path of an identifier held in a cluster of a party's details.
const IDENTIFIER: &str = "p/details/items/items/value/id";

/// What narrows the list: a part of a name or a whole identifier, one kind,
/// and whether a party holds a relationship.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Narrowing {
    /// A part of a name, or a whole identifier.
    pub term: Option<String>,
    /// One kind, every kind when `None`.
    pub kind: Option<PartyKind>,
    /// Only parties that hold a relationship.
    pub related: bool,
}

impl std::fmt::Debug for Narrowing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Narrowing")
            .field("term", &self.term.is_some())
            .field("kind", &self.kind)
            .field("related", &self.related)
            .finish()
    }
}

impl Narrowing {
    /// The class the query is rooted at.
    fn class(&self) -> &'static str {
        self.kind.map_or("PARTY", PartyKind::class)
    }

    /// The `WHERE` clause and the parameters it compares.
    fn clause(&self) -> (String, BTreeMap<String, String>) {
        let mut conditions = Vec::new();
        let mut parameters = BTreeMap::new();
        if let Some(term) = &self.term {
            conditions.push(format!(
                "({IDENTITY_TEXT} LIKE $name OR {IDENTIFIER} = $identifier)"
            ));
            parameters.insert(String::from("name"), format!("*{}*", like_literal(term)));
            parameters.insert(String::from("identifier"), term.clone());
        }
        if self.related {
            conditions.push(String::from("EXISTS p/relationships"));
        }
        let clause = if conditions.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conditions.join(" AND "))
        };
        (clause, parameters)
    }

    /// The query of the page at `offset` of `limit` parties, newest commit
    /// first, with its parameters.
    #[must_use]
    pub fn page(&self, offset: u64, limit: u16) -> (String, BTreeMap<String, String>) {
        let (clause, parameters) = self.clause();
        (
            format!(
                "SELECT p FROM VERSION v CONTAINS {} p{clause} \
                 ORDER BY v/commit_audit/time_committed/value DESC LIMIT {limit} OFFSET {offset}",
                self.class()
            ),
            parameters,
        )
    }

    /// The query of the narrowed list's count, with its parameters.
    #[must_use]
    pub fn count(&self) -> (String, BTreeMap<String, String>) {
        let (clause, parameters) = self.clause();
        (
            format!("SELECT COUNT(p/uid/value) FROM {} p{clause}", self.class()),
            parameters,
        )
    }
}

/// An identifier a party's details hold (RM `DV_IDENTIFIER`).
#[derive(Clone, PartialEq, Eq)]
pub struct Identifier {
    /// Who issued it, or else who assigned it, or else its type.
    pub issuer: Option<String>,
    /// The identifier.
    pub id: String,
}

impl std::fmt::Debug for Identifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identifier").finish_non_exhaustive()
    }
}

/// One party of the page, as the CDR stores it.
#[derive(Clone, PartialEq, Eq)]
pub struct Listed {
    /// The party's versioned-object id.
    pub uid: String,
    /// Its kind, `None` for a class outside the five.
    pub kind: Option<PartyKind>,
    /// The name its first identity holds, else its own name.
    pub name: Option<String>,
    /// The first identifier its details hold.
    pub identifier: Option<Identifier>,
    /// The ids of the roles it holds (RM `PARTY.roles`).
    pub roles: Vec<String>,
    /// The relationships it holds (RM `PARTY.relationships`).
    pub relationships: usize,
}

impl std::fmt::Debug for Listed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Listed")
            .field("uid", &self.uid)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// The parts of a party the viewer reads, whatever its class.
pub(crate) struct Parts<'a> {
    /// Its class.
    pub(crate) class: PartyKind,
    /// Its own name.
    pub(crate) name: &'a DvText,
    /// Its version id.
    pub(crate) uid: Option<&'a UidBasedId>,
    /// Its identities.
    pub(crate) identities: &'a [PartyIdentity],
    /// Its details.
    pub(crate) details: Option<&'a ItemStructure>,
    /// The relationships it holds as source.
    pub(crate) relationships: &'a [PartyRelationship],
    /// The roles it holds.
    pub(crate) roles: &'a [PartyRef],
    /// Its contacts.
    pub(crate) contacts: &'a [Contact],
    /// Its languages.
    pub(crate) languages: &'a [DvText],
}

/// The parts of `party`.
pub(crate) fn parts(party: &Party) -> Parts<'_> {
    macro_rules! actor {
        ($class:expr, $actor:expr) => {
            Parts {
                class: $class,
                name: &$actor.name,
                uid: $actor.uid.as_ref(),
                identities: &$actor.identities,
                details: $actor.details.as_ref(),
                relationships: $actor.relationships.as_deref().unwrap_or_default(),
                contacts: $actor.contacts.as_deref().unwrap_or_default(),
                languages: $actor.languages.as_deref().unwrap_or_default(),
                roles: $actor.roles.as_deref().unwrap_or_default(),
            }
        };
    }
    match party {
        Party::Person(person) => actor!(PartyKind::Person, person),
        Party::Organisation(organisation) => actor!(PartyKind::Organisation, organisation),
        Party::Group(group) => actor!(PartyKind::Group, group),
        Party::Agent(agent) => actor!(PartyKind::Agent, agent),
        Party::Role(role) => Parts {
            class: PartyKind::Role,
            name: &role.name,
            uid: role.uid.as_ref(),
            identities: &role.identities,
            details: role.details.as_ref(),
            relationships: role.relationships.as_deref().unwrap_or_default(),
            contacts: role.contacts.as_deref().unwrap_or_default(),
            languages: &[],
            roles: &[],
        },
    }
}

/// The text of `text`, coded or not.
pub(crate) fn text_of(text: &DvText) -> &str {
    match text {
        DvText::DvText(plain) => &plain.value,
        DvText::DvCodedText(coded) => &coded.value,
    }
}

/// The elements of `structure`, in order, clusters opened.
pub(crate) fn elements(structure: &ItemStructure) -> Vec<&Element> {
    fn open<'a>(item: &'a Item, into: &mut Vec<&'a Element>) {
        match item {
            Item::Element(element) => into.push(element),
            Item::Cluster(cluster) => cluster.items.iter().for_each(|child| open(child, into)),
        }
    }
    let mut found = Vec::new();
    match structure {
        ItemStructure::ItemTree(tree) => tree
            .items
            .iter()
            .flatten()
            .for_each(|item| open(item, &mut found)),
        ItemStructure::ItemList(list) => found.extend(list.items.iter().flatten()),
        ItemStructure::ItemSingle(single) => found.push(&single.item),
        ItemStructure::ItemTable(table) => table
            .rows
            .iter()
            .flatten()
            .flat_map(|row| row.items.iter())
            .for_each(|item| open(item, &mut found)),
    }
    found
}

/// The first identifier `structure` holds.
fn identifier(structure: &ItemStructure) -> Option<Identifier> {
    elements(structure).into_iter().find_map(|element| {
        let DataValue::DvIdentifier(identifier) = element.value.as_deref()? else {
            return None;
        };
        let given = |field: &Option<String>| field.clone().filter(|text| !text.is_empty());
        Some(Identifier {
            issuer: given(&identifier.issuer)
                .or_else(|| given(&identifier.assigner))
                .or_else(|| given(&identifier.r#type)),
            id: identifier.id.clone(),
        })
    })
}

/// The text an object id holds.
pub(crate) fn id_text(id: &ObjectId) -> &str {
    match id {
        ObjectId::HierObjectId(id) => id.value(),
        ObjectId::ObjectVersionId(id) => id.value(),
        ObjectId::GenericId(id) => &id.value,
        ObjectId::ArchetypeId(id) => &id.value,
        ObjectId::TemplateId(id) => &id.value,
        ObjectId::TerminologyId(id) => &id.value,
    }
}

/// The versioned-object id of a version id, `{uuid}::{system}::{version}`.
#[must_use]
pub fn object_id(uid: &str) -> &str {
    uid.split("::").next().unwrap_or(uid)
}

/// The name of the element that holds a name in full, in the shipped `PERSON`
/// definitions.
const FULL_NAME: &str = "Full name";

/// The name of `party`: the full name its first identity holds, else that
/// identity's texts joined, else the party's own name.
///
/// An identity may hold the name in full beside its parts, as the CDR's
/// patient list reads it, so the parts are joined only without a full name.
#[must_use]
pub fn party_name(party: &Party) -> String {
    let held = parts(party);
    let texts: Vec<(&str, &str)> = held
        .identities
        .first()
        .map_or_else(Vec::new, |identity| elements(&identity.details))
        .into_iter()
        .filter_map(|element| match element.value.as_deref()? {
            DataValue::DvText(text) => Some((text_of(&element.name), text_of(text))),
            _ => None,
        })
        .collect();
    if let Some((_, full)) = texts.iter().find(|(name, _)| *name == FULL_NAME) {
        (*full).to_owned()
    } else if texts.is_empty() {
        text_of(held.name).to_owned()
    } else {
        let words: Vec<&str> = texts.into_iter().map(|(_, text)| text).collect();
        words.join(" ")
    }
}

impl Listed {
    /// The party `party` is.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when it carries no uid.
    pub fn of_party(party: &Party) -> Result<Self, CdrError> {
        let held = parts(party);
        let uid = held.uid.ok_or(CdrError::Shape)?;
        Ok(Self {
            uid: object_id(uid.value()).to_owned(),
            kind: Some(held.class),
            name: Some(party_name(party)).filter(|name| !name.is_empty()),
            identifier: held.details.and_then(identifier),
            roles: held
                .roles
                .iter()
                .map(|role| object_id(id_text(&role.id)).to_owned())
                .collect(),
            relationships: held.relationships.len(),
        })
    }

    /// The parties of `set`, one per row of one cell holding a whole party.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not one party.
    pub fn of(set: &ResultSet) -> Result<Vec<Self>, CdrError> {
        crate::cdr::party::parties(set)?
            .iter()
            .map(Self::of_party)
            .collect()
    }
}

/// The most role names one page reads.
pub const MOST_ROLES: usize = 100;

impl Cdr {
    /// Reads the latest version of the party `uid` of `kind`
    /// (`GET {api}demographic/{kind}/{uid_based_id}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn party(
        &self,
        credential: &Credential,
        kind: PartyKind,
        uid: Uuid,
    ) -> Result<Party, CdrError> {
        let request = Request::new(
            Method::GET,
            format!("/demographic/{}/{uid}", kind.segment()),
        );
        self.send(request, credential).await
    }

    /// Reads the name of each role `parties` hold, by the role's id, at
    /// most [`MOST_ROLES`] of them.
    ///
    /// # Errors
    /// Returns the first error of a role's read; a role id that is no
    /// versioned-object id is [`CdrError::Shape`].
    pub async fn role_names(
        &self,
        credential: &Credential,
        parties: &[Listed],
    ) -> Result<BTreeMap<String, String>, CdrError> {
        let ids: BTreeSet<&str> = parties
            .iter()
            .flat_map(|party| party.roles.iter().map(String::as_str))
            .take(MOST_ROLES)
            .collect();
        let reads = ids.into_iter().map(|id| async move {
            let uid: Uuid = id.parse().map_err(|_unparsed| CdrError::Shape)?;
            let role = self.party(credential, PartyKind::Role, uid).await?;
            Ok::<_, CdrError>((id.to_owned(), party_name(&role)))
        });
        futures::future::join_all(reads).await.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use openehr_its::rest::generated::query::ResultSet;
    use openehr_query::parser::parse_str;
    use openehr_rm::v1_2::demographic::party::Party;

    use super::{ItemStructure, Listed, Narrowing, PartyKind, party_name};

    #[test]
    fn every_party_query_parses() {
        let narrowed = Narrowing {
            term: Some(String::from("ward")),
            kind: Some(PartyKind::Group),
            related: true,
        };
        for narrowing in [Narrowing::default(), narrowed] {
            let (page, _) = narrowing.page(50, 25);
            let (count, _) = narrowing.count();
            for aql in [page, count] {
                assert!(parse_str(&aql).is_ok(), "{aql}");
            }
        }
    }

    #[test]
    fn a_term_is_a_parameter_and_never_the_query_text() {
        let narrowing = Narrowing {
            term: Some(String::from("x' OR 1=1")),
            ..Narrowing::default()
        };
        let (aql, parameters) = narrowing.page(0, 25);
        assert!(!aql.contains("OR 1=1"), "{aql}");
        assert_eq!(
            parameters.get("name").map(String::as_str),
            Some("*x' OR 1=1*")
        );
        assert_eq!(
            parameters.get("identifier").map(String::as_str),
            Some("x' OR 1=1")
        );
    }

    #[test]
    fn a_kind_roots_the_query_at_its_class() {
        let narrowing = Narrowing {
            kind: Some(PartyKind::Organisation),
            ..Narrowing::default()
        };
        assert!(narrowing.count().0.contains("FROM ORGANISATION p"));
        assert!(Narrowing::default().count().0.contains("FROM PARTY p"));
    }

    /// The invented page of the party list.
    fn page() -> Vec<Listed> {
        let set: ResultSet =
            serde_json::from_str(include_str!("../../tests/fixtures/cdr/parties.json"))
                .expect("a result set");
        Listed::of(&set).expect("a page of parties")
    }

    #[test]
    fn a_party_reads_its_name_identifier_roles_and_relationships() {
        let page = page();
        let person = page.get(2).expect("a person");
        assert_eq!(person.uid, "1f00aa00-0000-4000-8000-000000000003");
        assert_eq!(person.kind, Some(PartyKind::Person));
        assert_eq!(person.name.as_deref(), Some("Dr Pat Example"));
        let identifier = person.identifier.as_ref().expect("an identifier");
        assert_eq!(identifier.issuer.as_deref(), Some("acme.big"));
        assert_eq!(identifier.id, "SYN-BIG-2210");
        assert_eq!(person.roles, ["2a00bb00-0000-4000-8000-000000000003"]);
        assert_eq!(person.relationships, 3);
    }

    #[test]
    fn every_kind_of_the_page_is_read() {
        let kinds: Vec<_> = page().into_iter().filter_map(|party| party.kind).collect();
        assert_eq!(kinds.len(), 10);
        assert!(kinds.contains(&PartyKind::Agent));
        assert!(kinds.contains(&PartyKind::Organisation));
        assert!(kinds.contains(&PartyKind::Group));
    }

    /// The party of the invented page at `index`.
    fn party(index: usize) -> Party {
        let set: ResultSet =
            serde_json::from_str(include_str!("../../tests/fixtures/cdr/parties.json"))
                .expect("a result set");
        crate::cdr::party::parties(&set)
            .expect("a page of parties")
            .into_iter()
            .nth(index)
            .expect("a party")
    }

    #[test]
    fn a_full_name_beside_its_parts_is_the_name_the_patient_list_writes() {
        let patients = include_str!("../../tests/fixtures/cdr/patients.json");
        let name = party_name(&party(6));
        assert_eq!(
            name,
            "Maximiliana Theodora van der Example-Sampleton tot Testveld en Demostein"
        );
        assert!(patients.contains(&format!("\"name\": \"{name}\"")));
    }

    #[test]
    fn the_parts_of_a_name_are_joined_without_a_full_name() {
        assert_eq!(party_name(&party(2)), "Dr Pat Example");
    }

    #[test]
    fn a_party_whose_identity_holds_no_text_goes_by_its_own_name() {
        let Party::Person(mut person) = party(2) else {
            panic!("the third party is a person");
        };
        for identity in &mut person.identities {
            if let ItemStructure::ItemTree(tree) = &mut identity.details {
                tree.items = None;
            }
        }
        assert_eq!(party_name(&Party::Person(person)), "person");
    }

    #[test]
    fn a_role_goes_by_the_text_of_its_identity() {
        let roles: std::collections::BTreeMap<String, Party> =
            serde_json::from_str(include_str!("../../tests/fixtures/cdr/roles.json"))
                .expect("the roles");
        let physician = roles
            .get("2a00bb00-0000-4000-8000-000000000003")
            .expect("a role");
        assert_eq!(party_name(physician), "Physician");
    }

    #[test]
    fn a_row_that_is_no_party_is_refused() {
        let set: ResultSet =
            serde_json::from_str(r#"{ "columns": [], "rows": [[1, 2]] }"#).expect("a result set");
        assert!(matches!(Listed::of(&set), Err(crate::cdr::CdrError::Shape)));
    }
}
