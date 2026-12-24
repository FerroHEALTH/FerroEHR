// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The grants of the access policy, read as the CDR's policy parties.
//!
//! The lists are the CDR's demographic AQL (`POST {api}query/aql` rooted at
//! `ROLE`, `AGENT` and `PARTY_RELATIONSHIP`, FerroEHR's extension of QUERY
//! 1.1), so the CDR's policy-party rule decides what a user sees: an
//! administrator reads every policy party, anyone else an empty list. One
//! role is the Demographic API's `GET /demographic/role/{uid_based_id}` and
//! its versions `GET /demographic/versioned_party/{uid}/revision_history`
//! (ITS-REST 1.1.0 Demographic API).
//!
//! A `ROLE` grants an operation when its `CAPABILITY.credentials` hold an
//! element whose value is a `DV_CODED_TEXT` of the draft `openehr_access`
//! terminology; an element whose name is such a code qualifies the grant. An
//! actor is a client through an element named `openehr_access::client_id`
//! holding a `DV_IDENTIFIER`, and acts for a provider through an
//! `openehr_access::acts_for` relationship. No openEHR specification governs
//! grants: FerroEHR's own design over its draft access control package.

use std::collections::BTreeMap;

use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::representation::element::Element;
use openehr_rm::v1_2::data_types::basic::data_value::DataValue;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date::DvDate;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::demographic::party::Party;
use serde::Deserialize as _;
use uuid::Uuid;

use crate::cdr::parties::{PartyKind, elements, id_text, object_id, text_of};
use crate::cdr::party_name::party_name;
use crate::cdr::{Cdr, CdrError, Credential};

/// The draft access control terminology.
pub const ACCESS: &str = "openehr_access";

/// The most rows one list reads; a longer list says so.
pub const MOST: usize = 500;

/// The roles holding a grant.
pub const ROLES: &str = "SELECT DISTINCT r FROM ROLE r CONTAINS CAPABILITY c CONTAINS ELEMENT e \
     WHERE e/value/defining_code/terminology_id/value = 'openehr_access' LIMIT 500";

/// The actors bound to an OAuth 2.0 client.
pub const AGENTS: &str = "SELECT DISTINCT a FROM AGENT a CONTAINS ELEMENT e \
     WHERE e/name/defining_code/terminology_id/value = 'openehr_access' \
     AND e/name/defining_code/code_string = 'client_id' LIMIT 500";

/// The acts-for relationships: source and target.
pub const ACTS_FOR: &str = "SELECT r/source/id/value, r/target/id/value FROM PARTY_RELATIONSHIP r \
     WHERE r/name/defining_code/terminology_id/value = 'openehr_access' \
     AND r/name/defining_code/code_string = 'acts_for' LIMIT 500";

/// Whether something the policy grants holds now, the nearer to holding the
/// lower.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Standing {
    /// It holds.
    InForce,
    /// Its period has yet to begin.
    Planned,
    /// Its period is over.
    Ended,
    /// A bound is no date or instant, so it holds at no time.
    Never,
}

impl Standing {
    /// Where a period between `begun` and `over` stands, each `None` for a
    /// bound that cannot be read.
    fn of(begun: Option<bool>, over: Option<bool>) -> Self {
        match (begun, over) {
            (None, _) | (_, None) => Self::Never,
            (_, Some(true)) => Self::Ended,
            (Some(false), Some(false)) => Self::Planned,
            (Some(true), Some(false)) => Self::InForce,
        }
    }
}

/// A code of the access terminology with its rubric.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Code {
    /// The code.
    pub code: String,
    /// The rubric the party wrote, the `DV_CODED_TEXT.value`.
    pub rubric: String,
}

/// An element that qualifies a grant: the code that names it and its text.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Qualifier {
    /// The code naming what it holds.
    pub code: String,
    /// The text of its value.
    pub text: String,
}

/// A `DV_INTERVAL<DV_DATE>` by its bounds, either open.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
pub struct Validity {
    /// The lower bound, an ISO 8601 date.
    pub lower: Option<String>,
    /// The upper bound, an ISO 8601 date.
    pub upper: Option<String>,
}

impl Validity {
    /// The bounds of `interval`, open when there is none.
    fn of(interval: Option<&DvInterval<DvDate>>) -> Self {
        let bound = |date: Option<&DvDate>| date.map(|date| date.value.clone());
        interval.map_or_else(Self::default, |interval| Self {
            lower: bound(interval.lower.as_ref()),
            upper: bound(interval.upper.as_ref()),
        })
    }

    /// Where the interval stands on `today`: an open bound holds every date,
    /// and a bound that is no date holds none, as the CDR reads it.
    #[must_use]
    pub fn standing(&self, today: jiff::civil::Date) -> Standing {
        let read = |bound: &str| -> Option<jiff::civil::Date> { bound.get(..10)?.parse().ok() };
        let begun = self
            .lower
            .as_deref()
            .map_or(Some(true), |lower| read(lower).map(|lower| lower <= today));
        let over = self
            .upper
            .as_deref()
            .map_or(Some(false), |upper| read(upper).map(|upper| upper < today));
        Standing::of(begun, over)
    }
}

/// One operation a capability grants, with what qualifies it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Grant {
    /// The operation.
    pub operation: Code,
    /// The elements that qualify it.
    pub qualifiers: Vec<Qualifier>,
    /// The capability's `time_validity`.
    pub validity: Validity,
}

impl Grant {
    /// Where the grant stands at `now`: its capability's validity on the date
    /// of `now` in UTC, with each `not_before` and `not_after`; a bound that is
    /// no instant holds at no time, as the CDR reads it.
    #[must_use]
    pub fn standing(&self, now: jiff::Timestamp) -> Standing {
        let instant = |text: &str| text.parse::<jiff::Timestamp>().ok();
        let today = now.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
        self.qualifiers
            .iter()
            .filter_map(|qualifier| match qualifier.code.as_str() {
                "not_before" => {
                    let begun = instant(&qualifier.text).map(|start| start <= now);
                    Some(Standing::of(begun, Some(false)))
                }
                "not_after" => {
                    let over = instant(&qualifier.text).map(|end| end < now);
                    Some(Standing::of(Some(true), over))
                }
                _ => None,
            })
            .fold(self.validity.standing(today), Ord::max)
    }
}

/// The party a role is performed by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Performer {
    /// Its versioned-object id.
    pub id: String,
    /// Its kind, when the reference names one of the five classes.
    pub kind: Option<PartyKind>,
}

/// A role that holds a grant.
#[derive(Clone, PartialEq, Eq)]
pub struct RoleGrant {
    /// The role's versioned-object id.
    pub id: String,
    /// The role's version id.
    pub version: String,
    /// The role's name.
    pub name: String,
    /// The grants of its capabilities, in order.
    pub grants: Vec<Grant>,
    /// The party that performs it.
    pub performer: Performer,
    /// The role's `time_validity`.
    pub validity: Validity,
}

impl std::fmt::Debug for RoleGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RoleGrant")
            .field("id", &self.id)
            .field("grants", &self.grants.len())
            .finish_non_exhaustive()
    }
}

impl RoleGrant {
    /// Where the role stands at `now`: its own validity on the date of `now` in
    /// UTC, and the nearest of its grants.
    #[must_use]
    pub fn standing(&self, now: jiff::Timestamp) -> Standing {
        let today = now.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
        let grants = self
            .grants
            .iter()
            .map(|grant| grant.standing(now))
            .min()
            .unwrap_or(Standing::Never);
        self.validity.standing(today).max(grants)
    }

    /// The grants the role `party` holds, `None` when it holds none.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when the party is no role or carries no
    /// version id.
    pub fn of(party: &Party) -> Result<Option<Self>, CdrError> {
        let Party::Role(role) = party else {
            return Err(CdrError::Shape);
        };
        let grants: Vec<Grant> = role
            .capabilities
            .iter()
            .flatten()
            .flat_map(|capability| {
                let validity = Validity::of(capability.time_validity.as_deref());
                grants_in(&capability.credentials, &validity)
            })
            .collect();
        if grants.is_empty() {
            return Ok(None);
        }
        let version = role.uid.as_ref().ok_or(CdrError::Shape)?.value().to_owned();
        Ok(Some(Self {
            id: object_id(&version).to_owned(),
            version,
            name: party_name(party),
            grants,
            performer: performer(&role.performer),
            validity: Validity::of(role.time_validity.as_deref()),
        }))
    }
}

/// The party `reference` names.
fn performer(reference: &PartyRef) -> Performer {
    Performer {
        id: object_id(id_text(&reference.id)).to_owned(),
        kind: PartyKind::of_class(&reference.r#type),
    }
}

/// The code `text` holds, when it is a code of the access terminology.
fn access_code(text: &DvText) -> Option<&DvCodedText> {
    match text {
        DvText::DvCodedText(coded) if coded.defining_code.terminology_id.value == ACCESS => {
            Some(coded)
        }
        DvText::DvCodedText(_) | DvText::DvText(_) => None,
    }
}

/// The text an element's value reads as, for a qualifier.
fn value_text(element: &Element) -> String {
    match element.value.as_deref() {
        Some(DataValue::DvText(text)) => text_of(text).to_owned(),
        Some(DataValue::DvIdentifier(identifier)) => identifier.id.clone(),
        Some(DataValue::DvDateTime(at)) => at.value.clone(),
        Some(DataValue::DvDate(day)) => day.value.clone(),
        Some(DataValue::DvBoolean(flag)) => flag.value.to_string(),
        _ => String::new(),
    }
}

/// The grants `credentials` hold: one per operation, each qualified by
/// every element named by an access code.
fn grants_in(credentials: &ItemStructure, validity: &Validity) -> Vec<Grant> {
    let held = elements(credentials);
    let qualifiers: Vec<Qualifier> = held
        .iter()
        .filter_map(|element| {
            let name = access_code(&element.name)?;
            Some(Qualifier {
                code: name.defining_code.code_string.clone(),
                text: value_text(element),
            })
        })
        .collect();
    held.iter()
        .filter_map(|element| match element.value.as_deref() {
            Some(DataValue::DvText(text)) => access_code(text),
            _ => None,
        })
        .map(|operation| Grant {
            operation: Code {
                code: operation.defining_code.code_string.clone(),
                rubric: operation.value.clone(),
            },
            qualifiers: qualifiers.clone(),
            validity: validity.clone(),
        })
        .collect()
}

/// An actor bound to an OAuth 2.0 client.
#[derive(Clone, PartialEq, Eq)]
pub struct SystemAgent {
    /// The actor's versioned-object id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The client id.
    pub client_id: String,
    /// The token issuer.
    pub issuer: String,
}

impl std::fmt::Debug for SystemAgent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SystemAgent")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl SystemAgent {
    /// The client the agent `party` is bound to, `None` when it names none.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when the party is no agent or carries no
    /// version id.
    pub fn of(party: &Party) -> Result<Option<Self>, CdrError> {
        let Party::Agent(agent) = party else {
            return Err(CdrError::Shape);
        };
        let structures = agent
            .details
            .iter()
            .chain(agent.identities.iter().map(|identity| &identity.details));
        let client = structures.flat_map(elements).find_map(|element| {
            let name = access_code(&element.name)?;
            let DataValue::DvIdentifier(identifier) = element.value.as_deref()? else {
                return None;
            };
            (name.defining_code.code_string == "client_id")
                .then(|| Some((identifier.issuer.clone()?, identifier.id.clone())))
                .flatten()
        });
        let Some((issuer, client_id)) = client else {
            return Ok(None);
        };
        let uid = agent.uid.as_ref().ok_or(CdrError::Shape)?;
        Ok(Some(Self {
            id: object_id(uid.value()).to_owned(),
            name: party_name(party),
            client_id,
            issuer,
        }))
    }
}

/// The whole parties of `set`, one per row of one cell.
fn parties(set: &ResultSet) -> Result<Vec<Party>, CdrError> {
    set.rows
        .iter()
        .map(|row| match row.as_slice() {
            [cell] => Party::deserialize(cell).map_err(|_unread| CdrError::Shape),
            _ => Err(CdrError::Shape),
        })
        .collect()
}

/// The roles of `set` that hold a grant.
///
/// # Errors
/// Returns [`CdrError::Shape`] when a row is no `ROLE` with a version id.
pub fn roles_of(set: &ResultSet) -> Result<Vec<RoleGrant>, CdrError> {
    let mut roles = Vec::new();
    for party in parties(set)? {
        roles.extend(RoleGrant::of(&party)?);
    }
    Ok(roles)
}

/// The system agents of `set`.
///
/// # Errors
/// Returns [`CdrError::Shape`] when a row is no `AGENT` with a version id.
pub fn agents_of(set: &ResultSet) -> Result<Vec<SystemAgent>, CdrError> {
    let mut agents = Vec::new();
    for party in parties(set)? {
        agents.extend(SystemAgent::of(&party)?);
    }
    Ok(agents)
}

/// The providers each actor acts for, by the actor's id, from the rows of
/// source and target ids.
///
/// # Errors
/// Returns [`CdrError::Shape`] when a row is not two ids.
pub fn acts_for_of(set: &ResultSet) -> Result<BTreeMap<String, Vec<String>>, CdrError> {
    let mut links: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in &set.rows {
        let [source, target] = row.as_slice() else {
            return Err(CdrError::Shape);
        };
        let (Some(source), Some(target)) = (source.as_str(), target.as_str()) else {
            return Err(CdrError::Shape);
        };
        links
            .entry(object_id(source).to_owned())
            .or_default()
            .push(object_id(target).to_owned());
    }
    Ok(links)
}

impl Cdr {
    /// Reads the latest version of the role `uid` and the grants it holds,
    /// `None` when it is a role that holds none.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`,
    /// [`CdrError::Shape`] when the party is no role, and the errors of the
    /// call.
    pub async fn role_grant(
        &self,
        credential: &Credential,
        uid: Uuid,
    ) -> Result<Option<RoleGrant>, CdrError> {
        RoleGrant::of(&self.party(credential, PartyKind::Role, uid).await?)
    }
}

#[cfg(test)]
mod tests {
    use openehr_query::parser::parse_str;

    use super::{ACTS_FOR, AGENTS, Code, Grant, Qualifier, ROLES, Standing, Validity};

    #[test]
    fn every_grant_query_parses() {
        for aql in [ROLES, AGENTS, ACTS_FOR] {
            assert!(parse_str(aql).is_ok(), "{aql}");
        }
    }

    #[test]
    fn an_open_validity_holds_every_date() {
        assert_eq!(
            Validity::default().standing(jiff::civil::date(1900, 1, 1)),
            Standing::InForce
        );
    }

    #[test]
    fn a_validity_holds_its_bounds_and_is_planned_before_and_ended_after_them() {
        let bounded = Validity {
            lower: Some(String::from("2026-01-01")),
            upper: Some(String::from("2026-12-31")),
        };
        for (today, standing) in [
            (jiff::civil::date(2025, 12, 31), Standing::Planned),
            (jiff::civil::date(2026, 1, 1), Standing::InForce),
            (jiff::civil::date(2026, 12, 31), Standing::InForce),
            (jiff::civil::date(2027, 1, 1), Standing::Ended),
        ] {
            assert_eq!(bounded.standing(today), standing, "{today}");
        }
    }

    #[test]
    fn a_bound_that_is_no_date_holds_on_no_date() {
        let broken = Validity {
            lower: Some(String::from("soon")),
            upper: None,
        };
        assert_eq!(
            broken.standing(jiff::civil::date(2026, 6, 1)),
            Standing::Never
        );
    }

    #[test]
    fn a_grant_stands_by_its_validity_and_its_instants_together() {
        let now: jiff::Timestamp = "2026-06-01T12:00:00Z".parse().expect("an instant");
        let grant = |code: &str, text: &str| Grant {
            operation: Code {
                code: String::from("read"),
                rubric: String::from("read"),
            },
            qualifiers: vec![Qualifier {
                code: code.to_owned(),
                text: text.to_owned(),
            }],
            validity: Validity::default(),
        };
        for (code, text, standing) in [
            ("scope", "ward4", Standing::InForce),
            ("not_before", "2026-06-01T12:00:00Z", Standing::InForce),
            ("not_before", "2026-06-01T12:00:01Z", Standing::Planned),
            ("not_after", "2026-06-01T11:59:59Z", Standing::Ended),
            ("not_after", "2026-06-01", Standing::Never),
        ] {
            assert_eq!(grant(code, text).standing(now), standing, "{code} {text}");
        }
        let over = Grant {
            validity: Validity {
                lower: None,
                upper: Some(String::from("2026-05-31")),
            },
            ..grant("not_before", "2027-01-01T00:00:00Z")
        };
        assert_eq!(over.standing(now), Standing::Ended);
    }
}
