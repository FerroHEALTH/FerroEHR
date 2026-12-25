// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A party page's props: the header every tab shares, the relationships in
//! both directions, and the details with the identifiers, contacts,
//! languages and versions.
//!
//! A person's identifier reaches the page as its last four characters only,
//! in the header and in the details alike. No specification governs the
//! page: our own design.

use std::collections::BTreeMap;
use std::fmt;

use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::representation::element::Element;
use openehr_rm::v1_2::data_types::basic::data_value::DataValue;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date::DvDate;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use serde::Serialize;

use crate::cdr::membership::membership_uid;
use crate::cdr::parties::{PartyKind, elements, id_text, object_id, parts, text_of};
use crate::cdr::party::Rows;
use crate::cdr::party_list::{Entry, Identified};
use crate::views::composition::Revision;
use crate::views::part::Part;
use crate::views::parties::last_of;
use crate::views::party_list::Named;
use crate::views::patients::Window;

/// What every tab of a party page shows above it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    /// The party, as the list names it.
    #[serde(flatten)]
    pub party: Named,
    /// Who performs a role, when the user may read that party.
    pub performer: Option<Named>,
    /// The number of the version shown.
    pub version: Option<u32>,
}

impl fmt::Debug for Header {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Header")
            .field("party", &self.party)
            .finish_non_exhaustive()
    }
}

/// Which way a relationship points from the party the page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    /// The party is its source.
    Outgoing,
    /// The party is its target.
    Incoming,
}

/// One relationship of the party.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Relationship {
    /// The versioned-object id of the party on the other end.
    pub other: String,
    /// That party's name, when the CDR named it.
    pub other_name: Option<String>,
    /// The relationship's name.
    pub name: String,
    /// The code of its name in the access terminology, such as `member_of`.
    pub code: Option<String>,
    /// Which way it points.
    pub direction: Direction,
    /// The first day it holds, an ISO 8601 date.
    pub from: Option<String>,
    /// The last day it holds, `None` while it is open.
    pub to: Option<String>,
    /// The versioned-object id of a person's membership, which has a page of
    /// its own.
    pub membership: Option<String>,
}

impl fmt::Debug for Relationship {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Relationship")
            .field("direction", &self.direction)
            .finish_non_exhaustive()
    }
}

/// A labelled value of the party's details or contacts.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    /// The element's name.
    pub label: String,
    /// Its value as text.
    pub value: String,
}

impl fmt::Debug for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Line").finish_non_exhaustive()
    }
}

/// One identifier of the party.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentifierRow {
    /// Its type.
    pub kind: Option<String>,
    /// The whole identifier: a party's that is no person, or an account.
    pub id: Option<String>,
    /// The last characters of a person's other identifier.
    pub last: Option<String>,
    /// Who issued it.
    pub issuer: Option<String>,
    /// Who assigned it.
    pub assigner: Option<String>,
}

impl fmt::Debug for IdentifierRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdentifierRow").finish_non_exhaustive()
    }
}

/// The Details tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Details {
    /// The values its details hold, identifiers left out.
    pub values: Vec<Line>,
    /// Its identifiers.
    pub identifiers: Vec<IdentifierRow>,
    /// The values its contacts' addresses hold.
    pub contacts: Vec<Line>,
    /// Its languages.
    pub languages: Vec<String>,
    /// Its versions, newest first.
    pub versions: Part<Vec<Revision>>,
}

/// The tab a party page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Tab {
    /// The relationships.
    Relationships,
    /// The details.
    Details,
}

/// A party page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartyPage {
    /// The tab it shows.
    pub tab: Tab,
    /// The header.
    pub header: Part<Header>,
    /// The relationships, on their tab.
    pub relationships: Option<Part<RelationshipList>>,
    /// The details, on their tab.
    pub details: Option<Details>,
}

/// `text` behind the bound its value carries (`DV_QUANTIFIED.magnitude_status`,
/// RM 1.2.0), such as "< 5".
fn bounded(status: Option<&str>, text: &str) -> String {
    match status {
        None | Some("=") => text.to_owned(),
        Some(status) => format!("{status} {text}"),
    }
}

/// `value` with the decimals `precision` states (`DV_QUANTITY.precision`, RM
/// 1.2.0), and with every digit it holds when it states none or fewer.
fn decimal(value: f64, precision: Option<i32>) -> String {
    let held = value.to_string();
    let Some(stated) = precision.and_then(|stated| usize::try_from(stated).ok()) else {
        return held;
    };
    let decimals = held
        .split_once('.')
        .map_or(0, |(_, decimals)| decimals.len());
    if decimals > stated {
        held
    } else {
        format!("{value:.stated$}")
    }
}

/// `text` with the accuracy of its value, half a range in the value's own
/// unit or in percent (`DV_AMOUNT.accuracy`, RM 1.2.0, where -1 is none).
fn accurate(text: &str, accuracy: Option<f64>, is_percent: Option<bool>) -> String {
    match accuracy {
        Some(half) if half >= 0.0 => {
            let unit = if is_percent == Some(true) { " %" } else { "" };
            format!("{text} ± {half}{unit}")
        }
        _ => text.to_owned(),
    }
}

/// Why `element` has no value: its null flavour and the reason it gives.
fn absence(element: &Element) -> Option<String> {
    let flavour = &element.null_flavour.as_ref()?.value;
    Some(match element.null_reason.as_deref() {
        Some(reason) => format!("({flavour}, {})", text_of(reason)),
        None => format!("({flavour})"),
    })
}

/// The text of `value`; an identifier, which has its own list, has none, and
/// a value that is no text or number is named by its class.
pub(crate) fn value_text(value: &DataValue) -> Option<String> {
    let text = match value {
        DataValue::DvIdentifier(_) => return None,
        DataValue::DvText(text) => text_of(text).to_owned(),
        DataValue::DvBoolean(flag) => flag.value.to_string(),
        DataValue::DvDate(date) => bounded(date.magnitude_status.as_deref(), &date.value),
        DataValue::DvDateTime(at) => bounded(at.magnitude_status.as_deref(), &at.value),
        DataValue::DvTime(time) => bounded(time.magnitude_status.as_deref(), &time.value),
        DataValue::DvDuration(span) => bounded(span.magnitude_status.as_deref(), &span.value),
        DataValue::DvCount(count) => bounded(
            count.magnitude_status.as_deref(),
            &accurate(
                &count.magnitude.to_string(),
                count.accuracy,
                count.accuracy_is_percent,
            ),
        ),
        DataValue::DvQuantity(quantity) => bounded(
            quantity.magnitude_status.as_deref(),
            &accurate(
                &format!(
                    "{} {}",
                    decimal(quantity.magnitude, quantity.precision),
                    quantity
                        .units_display_name
                        .as_ref()
                        .unwrap_or(&quantity.units)
                ),
                quantity.accuracy,
                quantity.accuracy_is_percent,
            ),
        ),
        DataValue::DvProportion(part) => bounded(
            part.magnitude_status.as_deref(),
            &format!(
                "{}/{}",
                decimal(part.numerator, part.precision),
                decimal(part.denominator, part.precision)
            ),
        ),
        DataValue::DvOrdinal(ordinal) => format!("{} {}", ordinal.value, ordinal.symbol.value),
        DataValue::DvScale(scale) => format!("{} {}", scale.value, scale.symbol.value),
        DataValue::DvParsable(parsable) => parsable.value.clone(),
        DataValue::DvInterval(_) => String::from("DV_INTERVAL"),
        DataValue::DvMultimedia(_) => String::from("DV_MULTIMEDIA"),
        DataValue::DvParagraph(_) => String::from("DV_PARAGRAPH"),
        DataValue::DvState(_) => String::from("DV_STATE"),
        DataValue::DvUri(_) => String::from("DV_URI"),
        DataValue::DvGeneralTimeSpecification(_) => String::from("DV_GENERAL_TIME_SPECIFICATION"),
        DataValue::DvPeriodicTimeSpecification(_) => String::from("DV_PERIODIC_TIME_SPECIFICATION"),
    };
    Some(text)
}

/// The labelled values of `structure`, identifiers left out.
fn lines(structure: &ItemStructure) -> Vec<Line> {
    elements(structure)
        .into_iter()
        .filter_map(|element| {
            Some(Line {
                label: text_of(&element.name).to_owned(),
                value: match element.value.as_deref() {
                    Some(value) => value_text(value)?,
                    None => absence(element)?,
                },
            })
        })
        .collect()
}

/// The identifiers of `structure`, a person's masked but for those `listed`
/// shows whole, which sign the person in.
fn identifiers(
    structure: &ItemStructure,
    person: bool,
    listed: &[Identified],
) -> Vec<IdentifierRow> {
    elements(structure)
        .into_iter()
        .filter_map(|element| match element.value.as_deref()? {
            DataValue::DvIdentifier(identifier) => {
                let whole = !person
                    || listed.iter().any(|one| {
                        !one.masked && one.id == identifier.id && one.issuer == identifier.issuer
                    });
                Some(IdentifierRow {
                    kind: identifier.r#type.clone(),
                    id: whole.then(|| identifier.id.clone()),
                    last: (!whole).then(|| last_of(&identifier.id)),
                    issuer: identifier.issuer.clone(),
                    assigner: identifier.assigner.clone(),
                })
            }
            _ => None,
        })
        .collect()
}

/// The first and last days of `validity`.
fn period(validity: Option<&DvInterval<DvDate>>) -> (Option<String>, Option<String>) {
    validity.map_or((None, None), |interval| {
        (
            interval.lower.as_ref().map(|date| date.value.clone()),
            interval.upper.as_ref().map(|date| date.value.clone()),
        )
    })
}

/// The code of `name` in the terminology of the draft access control package.
fn access_code(name: &DvText) -> Option<String> {
    match name {
        DvText::DvCodedText(name)
            if name.defining_code.terminology_id.value == "openehr_access" =>
        {
            Some(name.defining_code.code_string.clone())
        }
        DvText::DvCodedText(_) | DvText::DvText(_) => None,
    }
}

/// The versioned-object ids of the parties at the other end of `apart`, the
/// relationships stored on their own of the party `uid`.
#[must_use]
pub fn ends(apart: &[PartyRelationship], uid: &str) -> Vec<String> {
    apart
        .iter()
        .map(|relationship| other_end(relationship, uid).0.to_owned())
        .collect()
}

/// The other end of `relationship` from the party `uid`, and which way it
/// points from there.
fn other_end<'a>(relationship: &'a PartyRelationship, uid: &str) -> (&'a str, Direction) {
    let source = object_id(id_text(&relationship.source.id));
    if source == uid {
        (
            object_id(id_text(&relationship.target.id)),
            Direction::Outgoing,
        )
    } else {
        (source, Direction::Incoming)
    }
}

/// The relationship row of `relationship`, its other end `other`.
fn row(relationship: &PartyRelationship, other: &str, direction: Direction) -> Relationship {
    let (from, to) = period(relationship.time_validity.as_deref());
    Relationship {
        other: object_id(other).to_owned(),
        other_name: None,
        name: text_of(&relationship.name).to_owned(),
        code: access_code(&relationship.name),
        direction,
        from,
        to,
        membership: membership_uid(relationship).map(str::to_owned),
    }
}

impl Header {
    /// The header of `party`, of which the CDR's list says `listed`.
    #[must_use]
    pub fn of(party: &Party, listed: Entry) -> Self {
        Self {
            party: listed.party.into(),
            performer: listed.performer.map(Named::from),
            version: parts(party)
                .uid
                .and_then(|uid| uid.value().rsplit("::").next()?.parse().ok()),
        }
    }
}

/// A page of a party's relationships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationshipList {
    /// The relationships: the party's own, then those other parties hold with
    /// it, then those stored on their own.
    pub rows: Vec<Relationship>,
    /// The zero-based page.
    pub index: u32,
    /// The page size.
    pub size: u16,
    /// Whether another page may follow. The CDR counts no care relationship,
    /// so the list has no total.
    pub more: bool,
}

/// The part of each list a page takes, the three read one after another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slots {
    /// Of the relationships the party holds itself.
    pub own: Rows,
    /// Of the parties that hold one with it.
    pub sources: Rows,
    /// Of the relationships stored on their own, whose number is not known.
    pub apart: Rows,
}

impl Slots {
    /// The slots of the page `window` over `own` relationships, `sources`
    /// parties and the relationships stored on their own after them.
    #[must_use]
    pub fn of(window: Window, own: u64, sources: u64) -> Self {
        let from = u64::from(window.index).saturating_mul(u64::from(window.size));
        let to = from.saturating_add(u64::from(window.size));
        let within = |first: u64, last: u64| {
            let (start, end) = (from.clamp(first, last), to.clamp(first, last));
            Rows {
                offset: start.saturating_sub(first),
                limit: end.saturating_sub(start),
            }
        };
        let known = own.saturating_add(sources);
        Self {
            own: within(0, own),
            sources: within(own, known),
            apart: within(known, u64::MAX),
        }
    }
}

/// The relationships of `rows` that `party` holds itself.
#[must_use]
pub fn own(party: &Party, rows: Rows) -> Vec<&PartyRelationship> {
    let count = |rows: u64| usize::try_from(rows).unwrap_or(usize::MAX);
    parts(party)
        .relationships
        .iter()
        .skip(count(rows.offset))
        .take(count(rows.limit))
        .collect()
}

/// How many relationships `party` holds itself.
#[must_use]
pub fn held(party: &Party) -> u64 {
    u64::try_from(parts(party).relationships.len()).unwrap_or(u64::MAX)
}

/// The ids of the parties `own` point to.
#[must_use]
pub fn targets(own: &[&PartyRelationship]) -> Vec<String> {
    own.iter()
        .map(|relationship| object_id(id_text(&relationship.target.id)).to_owned())
        .collect()
}

/// The rows of the party `uid`: its `own`, outgoing, those of `sources` that
/// target it, incoming, and those stored on their own, `apart`, either way,
/// named from `names`.
#[must_use]
pub fn relationships(
    uid: &str,
    own: &[&PartyRelationship],
    sources: &[Party],
    apart: &[PartyRelationship],
    names: &BTreeMap<String, String>,
) -> Vec<Relationship> {
    let mut rows: Vec<Relationship> = own
        .iter()
        .map(|relationship| {
            row(
                relationship,
                id_text(&relationship.target.id),
                Direction::Outgoing,
            )
        })
        .map(|mut row| {
            row.other_name = names.get(&row.other).cloned();
            row
        })
        .collect();
    for source in sources {
        let held = parts(source);
        let Some(source_uid) = held.uid.map(|id| object_id(id.value()).to_owned()) else {
            continue;
        };
        for relationship in held.relationships {
            if object_id(id_text(&relationship.target.id)) == uid {
                let mut incoming = row(relationship, &source_uid, Direction::Incoming);
                incoming.other_name = Some(crate::cdr::party_name::party_name(source));
                rows.push(incoming);
            }
        }
    }
    rows.extend(apart.iter().map(|relationship| {
        let (other, direction) = other_end(relationship, uid);
        let mut row = row(relationship, other, direction);
        row.other_name = names.get(&row.other).cloned();
        row
    }));
    rows
}

impl Details {
    /// The details of `party`, whose identifiers the CDR's list says as
    /// `listed`, with `versions`.
    #[must_use]
    pub fn of(party: &Party, listed: &[Identified], versions: Part<Vec<Revision>>) -> Self {
        let held = parts(party);
        let person = held.class == PartyKind::Person;
        Self {
            values: held.details.map_or_else(Vec::new, lines),
            identifiers: held
                .details
                .map_or_else(Vec::new, |details| identifiers(details, person, listed)),
            contacts: held
                .contacts
                .iter()
                .flat_map(|contact| contact.addresses.iter())
                .flat_map(|address| lines(&address.details))
                .collect(),
            languages: held
                .languages
                .iter()
                .map(|language| text_of(language).to_owned())
                .collect(),
            versions,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_magnitude_has_the_decimals_it_was_stated_in() {
        assert_eq!("5.0", super::decimal(5.0, Some(1)));
        assert_eq!("5", super::decimal(5.0, None));
        assert_eq!("5", super::decimal(5.0, Some(-1)));
        assert_eq!("0.04", super::decimal(0.04, Some(1)));
    }

    #[test]
    fn an_accuracy_is_written_where_one_was_recorded() {
        assert_eq!(
            "82 kg ± 5 %",
            super::accurate("82 kg", Some(5.0), Some(true))
        );
        assert_eq!("82 kg ± 0.5", super::accurate("82 kg", Some(0.5), None));
        assert_eq!("82 kg", super::accurate("82 kg", Some(-1.0), None));
    }

    #[test]
    fn a_bound_is_written_before_its_value() {
        assert_eq!("< 5 kg", super::bounded(Some("<"), "5 kg"));
        assert_eq!("5 kg", super::bounded(Some("="), "5 kg"));
        assert_eq!("5 kg", super::bounded(None, "5 kg"));
    }

    use std::collections::BTreeMap;

    use openehr_its::rest::generated::query::ResultSet;

    use crate::cdr::party::parties;
    use crate::cdr::party_list::{Identified, PartyList};
    use crate::views::part::Part;

    use super::{Details, Direction, Header, Rows, Slots, held, own, relationships, targets};
    use crate::views::patients::Window;

    #[test]
    fn a_page_takes_each_relationship_once_and_in_order() {
        let take = |index, own, sources| {
            let slots = Slots::of(Window { index, size: 25 }, own, sources);
            [slots.own, slots.sources, slots.apart].map(|rows| (rows.offset, rows.limit))
        };
        assert_eq!(take(0, 4, 3), [(0, 4), (0, 3), (0, 18)]);
        assert_eq!(take(1, 4, 3), [(4, 0), (3, 0), (18, 25)]);
        assert_eq!(take(0, 4, 40), [(0, 4), (0, 21), (0, 0)]);
        assert_eq!(take(1, 4, 40), [(4, 0), (21, 19), (0, 6)]);
        assert_eq!(take(0, 0, 0), [(0, 0), (0, 0), (0, 25)]);
        assert_eq!(take(0, 25, 0), [(0, 25), (0, 0), (0, 0)]);
    }

    fn page() -> Vec<openehr_rm::v1_2::demographic::party::Party> {
        let set: ResultSet =
            serde_json::from_str(include_str!("../../tests/fixtures/cdr/parties.json"))
                .expect("a result set");
        parties(&set).expect("the parties")
    }

    #[test]
    fn a_persons_header_masks_the_identifier_and_names_the_version() {
        let person = page().swap_remove(2);
        let list: PartyList =
            serde_json::from_str(include_str!("../../tests/fixtures/cdr/party-list.json"))
                .expect("a party list");
        let listed = list.parties.into_iter().nth(2).expect("the person");
        let header = Header::of(&person, listed);
        let identifier = header.party.identifier.expect("an identifier");
        assert_eq!(identifier.id, None);
        assert_eq!(identifier.last.as_deref(), Some("2210"));
        assert_eq!(header.version, Some(2));
    }

    #[test]
    fn an_identifier_that_signs_a_person_in_is_shown_whole() {
        let person = page().swap_remove(2);
        let account = Identified {
            issuer: Some(String::from("acme.big")),
            id: String::from("SYN-BIG-2210"),
            masked: false,
        };
        let details = Details::of(&person, &[account], Part::Read { value: Vec::new() });
        let identifier = details.identifiers.first().expect("an identifier");
        assert_eq!(identifier.id.as_deref(), Some("SYN-BIG-2210"));
        assert_eq!(identifier.last, None);
    }

    #[test]
    fn a_persons_details_mask_every_identifier() {
        let person = page().swap_remove(2);
        let details = Details::of(&person, &[], Part::Read { value: Vec::new() });
        let identifier = details.identifiers.first().expect("an identifier");
        assert_eq!(identifier.id, None);
        assert_eq!(identifier.last.as_deref(), Some("2210"));
        assert!(
            details
                .values
                .iter()
                .all(|line| !line.value.contains("2210")),
            "an identifier is no value line"
        );
        assert_eq!(details.languages, ["nl", "en"]);
        assert_eq!(
            details.contacts.first().map(|line| line.value.as_str()),
            Some("p.example@acme.example")
        );
    }

    #[test]
    fn relationships_run_both_ways() {
        let all = page();
        let ward = all.get(1).expect("the ward");
        let target = "1f00aa00-0000-4000-8000-000000000001";
        let names = BTreeMap::from([(target.to_owned(), String::from("Acme Hospital"))]);
        let all_rows = Rows {
            offset: 0,
            limit: 25,
        };
        let own = own(ward, all_rows);
        assert_eq!(held(ward), 4);
        assert_eq!(targets(&own).len(), 4);
        assert_eq!(targets(&own).first().map(String::as_str), Some(target));
        let sources: Vec<_> = all.iter().skip(2).cloned().collect();
        let rows = relationships(
            "1f00aa00-0000-4000-8000-000000000002",
            &own,
            &sources,
            &[],
            &names,
        );
        assert_eq!(rows.len(), 7);
        let first = rows.first().expect("a relationship");
        assert_eq!(first.direction, Direction::Outgoing);
        assert_eq!(first.other_name.as_deref(), Some("Acme Hospital"));
    }
}
