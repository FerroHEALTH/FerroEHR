// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a person changes of a stored care relationship: its care role, its
//! period, or its end.
//!
//! Each part the form shows is compared with the relationship, and only a
//! part that differs is written. The rest goes back as the CDR sent it: the
//! mappings of an unchanged role and the included flags of an unchanged bound
//! among it. No openEHR specification governs the form: our own design over
//! the draft access control package, Care Relationships.

use jiff::civil::Date;
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::representation::element::Element;
use openehr_rm::v1_2::data_structures::representation::item::Item;
use openehr_rm::v1_2::data_types::basic::data_value::DataValue;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date::DvDate;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;

use crate::cdr::care_write::{CareRole, coded, day};

/// The code that names the element holding the care role.
const CARE_ROLE: &str = "care_role";

/// A relationship as the form posts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    /// The care role chosen, `None` for a stored role the form cannot show.
    pub role: Option<CareRole>,
    /// The first day, `None` for an empty field.
    pub from: Option<Date>,
    /// The last day, `None` for an empty field.
    pub until: Option<Date>,
}

/// A change the relationship has no place for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unwritable {
    /// Its details hold no care role to replace.
    #[error("the relationship holds no care role to replace")]
    Role,
    /// It has not begun, so there is nothing to end.
    #[error("the relationship has not begun")]
    NotBegun,
}

/// The whole day `date` holds, `None` for a year or a month alone, which a
/// date field cannot show.
#[must_use]
pub fn whole_day(date: &DvDate) -> Option<Date> {
    date.value.parse().ok()
}

/// Whether `text` is the coded text of `code`.
fn is_code(text: &DvText, code: &str) -> bool {
    matches!(text, DvText::DvCodedText(coded) if coded.defining_code.code_string == code)
}

/// The element of `details` that holds the care role.
fn role_element(details: &mut Option<ItemStructure>) -> Option<&mut Element> {
    let Some(ItemStructure::ItemTree(tree)) = details else {
        return None;
    };
    tree.items.iter_mut().flatten().find_map(|item| match item {
        Item::Element(element) if is_code(&element.name, CARE_ROLE) => Some(&mut **element),
        _ => None,
    })
}

/// Whether `element` already holds `role`, by its code and terminology.
fn holds(element: &Element, role: &CareRole) -> bool {
    matches!(
        element.value.as_deref(),
        Some(DataValue::DvText(DvText::DvCodedText(held)))
            if held.defining_code.code_string == role.code
                && held.defining_code.terminology_id.value == role.terminology
    )
}

/// Has `element` hold `role`; one that holds its code already stays as it is,
/// with the mappings no form shows.
pub(crate) fn take_role(element: &mut Element, role: &CareRole) {
    if !holds(element, role) {
        element.value = Some(Box::new(DataValue::DvText(coded(
            &role.text,
            &role.code,
            &role.terminology,
        ))));
        element.null_flavour = None;
        element.null_reason = None;
    }
}

/// The period of `relationship`, one with no bounds when it carries none.
fn period(relationship: &mut PartyRelationship) -> &mut DvInterval<DvDate> {
    relationship.time_validity.get_or_insert_with(|| {
        Box::new(DvInterval {
            lower: None,
            upper: None,
            lower_unbounded: true,
            upper_unbounded: true,
            lower_included: false,
            upper_included: false,
        })
    })
}

/// The first and the last day the form shows of `relationship`: a bound that
/// is no whole day is shown as an empty field.
#[must_use]
pub fn shown_days(relationship: &PartyRelationship) -> (Option<Date>, Option<Date>) {
    let validity = relationship.time_validity.as_deref();
    let from = validity
        .filter(|validity| !validity.lower_unbounded)
        .and_then(|validity| validity.lower.as_ref());
    let until = validity
        .filter(|validity| !validity.upper_unbounded)
        .and_then(|validity| validity.upper.as_ref());
    (from.and_then(whole_day), until.and_then(whole_day))
}

/// `relationship` with the parts of `written` that differ from it.
///
/// A new bound belongs to the period, as the form's first and last day do; an
/// emptied one opens it. An unchanged bound keeps its included flag, and an
/// unchanged role its text, mappings and preferred term.
///
/// # Errors
/// Returns [`Unwritable::Role`] for a new role of a relationship whose
/// details hold none.
pub fn edited(
    mut relationship: PartyRelationship,
    written: &Written,
) -> Result<PartyRelationship, Unwritable> {
    if let Some(role) = &written.role {
        let element = role_element(&mut relationship.details).ok_or(Unwritable::Role)?;
        take_role(element, role);
    }
    let (from, until) = shown_days(&relationship);
    if written.from != from {
        let period = period(&mut relationship);
        period.lower = written.from.map(day);
        period.lower_unbounded = written.from.is_none();
        period.lower_included = written.from.is_some();
    }
    if written.until != until {
        let period = period(&mut relationship);
        period.upper = written.until.map(day);
        period.upper_unbounded = written.until.is_none();
        period.upper_included = written.until.is_some();
    }
    Ok(relationship)
}

/// `relationship` ended on `today`, the first day it no longer holds.
///
/// The bound is left out of the period, so the CDR admits nobody by it from
/// this moment on. `today` is the day in UTC, the one the CDR judges a
/// relationship on.
///
/// # Errors
/// Returns [`Unwritable::NotBegun`] for one whose first day is after `today`:
/// closing it would end it before it starts.
pub fn ended(
    mut relationship: PartyRelationship,
    today: Date,
) -> Result<PartyRelationship, Unwritable> {
    if shown_days(&relationship)
        .0
        .is_some_and(|first| first > today)
    {
        return Err(Unwritable::NotBegun);
    }
    let period = period(&mut relationship);
    period.upper = Some(day(today));
    period.upper_unbounded = false;
    period.upper_included = false;
    Ok(relationship)
}

#[cfg(test)]
mod tests {
    use jiff::civil::{Date, date};
    use openehr_rm::v1_2::data_types::basic::data_value::DataValue;
    use openehr_rm::v1_2::data_types::quantity::date_time::dv_date::DvDate;
    use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
    use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
    use openehr_rm::v1_2::data_types::text::dv_text::DvText;
    use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;

    use super::{Unwritable, Written, edited, ended, role_element, shown_days};
    use crate::cdr::care_write::CareRole;

    /// What a form cannot show of a role: a mapping of its code.
    const ROLE: &str = r#"{"_type": "DV_CODED_TEXT", "value": "Attending physician",
        "defining_code": {"_type": "CODE_PHRASE", "code_string": "ATND", "preferred_term": "Attending",
            "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "HL7_ParticipationType"}},
        "mappings": [{"_type": "TERM_MAPPING", "match": "=", "target": {"_type": "CODE_PHRASE",
            "code_string": "405279007",
            "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "SNOMED-CT"}}}]}"#;

    /// A period of a year and a month, neither a day a date field can show.
    const PARTIAL: &str = r#"{"_type": "DV_INTERVAL",
        "lower": {"_type": "DV_DATE", "value": "2015"},
        "upper": {"_type": "DV_DATE", "value": "2027-03"},
        "lower_unbounded": false, "upper_unbounded": false,
        "lower_included": false, "upper_included": true}"#;

    const DAY: Date = date(2026, 12, 22);

    /// The invented relationships the care page's tests read.
    fn listed() -> Vec<PartyRelationship> {
        serde_json::from_str(include_str!(
            "../../tests/fixtures/cdr/care-relationships.json"
        ))
        .expect("the fixture")
    }

    /// The period from 16 December 2026, open or until a day that belongs to
    /// it when `included`.
    fn period(until: Option<(Date, bool)>) -> DvInterval<DvDate> {
        DvInterval {
            lower: Some(super::day(date(2026, 12, 16))),
            upper: until.map(|(day, _)| super::day(day)),
            lower_unbounded: false,
            upper_unbounded: until.is_none(),
            lower_included: true,
            upper_included: until.is_some_and(|(_, included)| included),
        }
    }

    /// A relationship of `period` whose role is [`ROLE`].
    fn stored(period: Option<DvInterval<DvDate>>) -> PartyRelationship {
        let mut one = listed().remove(0);
        one.time_validity = period.map(Box::new);
        let role: DvCodedText = serde_json::from_str(ROLE).expect("a DV_CODED_TEXT");
        role_element(&mut one.details).expect("the role").value =
            Some(Box::new(DataValue::DvText(DvText::DvCodedText(role))));
        one
    }

    /// The coded care role of `relationship`.
    fn role(mut relationship: PartyRelationship) -> DvCodedText {
        match role_element(&mut relationship.details).and_then(|element| element.value.take()) {
            Some(value) => match *value {
                DataValue::DvText(DvText::DvCodedText(role)) => role,
                other => panic!("a coded role, not {other:?}"),
            },
            None => panic!("the relationship holds a role"),
        }
    }

    /// What the form posts of `relationship` when nobody touched it.
    fn untouched(relationship: &PartyRelationship) -> Written {
        let role = role(relationship.clone());
        let (from, until) = shown_days(relationship);
        Written {
            role: Some(CareRole {
                text: role.value,
                code: role.defining_code.code_string,
                terminology: role.defining_code.terminology_id.value,
            }),
            from,
            until,
        }
    }

    fn consultant() -> CareRole {
        CareRole {
            text: String::from("consultant"),
            code: String::from("CON"),
            terminology: String::from("HL7_ParticipationType"),
        }
    }

    #[test]
    fn every_stored_relationship_saved_untouched_is_the_relationship() {
        for one in listed() {
            assert_eq!(Ok(one.clone()), edited(one.clone(), &untouched(&one)));
        }
    }

    #[test]
    fn what_the_form_does_not_show_saved_untouched_stays() {
        let partial = serde_json::from_str(PARTIAL).expect("a DV_INTERVAL");
        for held in [
            Some(period(None)),
            Some(period(Some((date(2027, 1, 31), true)))),
            Some(period(Some((date(2027, 1, 31), false)))),
            Some(partial),
            None,
        ] {
            let one = stored(held);
            assert_eq!(Ok(one.clone()), edited(one.clone(), &untouched(&one)));
        }
    }

    #[test]
    fn a_new_last_day_belongs_to_the_period_and_changes_nothing_else() {
        let one = stored(Some(period(Some((date(2027, 1, 31), false)))));
        let written = Written {
            until: Some(date(2027, 2, 28)),
            ..untouched(&one)
        };
        assert_eq!(
            Ok(stored(Some(period(Some((date(2027, 2, 28), true)))))),
            edited(one, &written)
        );
    }

    #[test]
    fn an_emptied_last_day_opens_the_period_again() {
        let one = stored(Some(period(Some((date(2027, 1, 31), true)))));
        let written = Written {
            until: None,
            ..untouched(&one)
        };
        assert_eq!(Ok(stored(Some(period(None)))), edited(one, &written));
    }

    #[test]
    fn a_new_role_replaces_the_code_and_what_belonged_to_it() {
        let one = stored(Some(period(Some((date(2027, 1, 31), false)))));
        let written = Written {
            role: Some(consultant()),
            ..untouched(&one)
        };
        let saved = edited(one.clone(), &written).expect("saved");
        assert_eq!(one.time_validity, saved.time_validity);
        let role = role(saved);
        assert_eq!("CON", role.defining_code.code_string);
        assert_eq!(None, role.mappings);
    }

    #[test]
    fn a_role_without_a_place_for_it_is_refused() {
        let mut one = stored(None);
        one.details = None;
        let written = Written {
            role: Some(consultant()),
            from: None,
            until: None,
        };
        assert_eq!(Err(Unwritable::Role), edited(one, &written));
    }

    // NOTE: draft access control package, Care Relationships: the CDR admits a carer on each day
    // its period holds, so the day of the end is left out of it.
    #[test]
    fn an_end_leaves_today_out_and_changes_nothing_else() {
        for held in [period(None), period(Some((date(2027, 1, 31), true)))] {
            assert_eq!(
                Ok(stored(Some(period(Some((DAY, false)))))),
                ended(stored(Some(held)), DAY)
            );
        }
    }

    #[test]
    fn a_relationship_that_began_today_ends_and_one_that_has_not_begun_does_not() {
        let one = stored(Some(period(None)));
        assert!(ended(one.clone(), date(2026, 12, 16)).is_ok());
        assert_eq!(Err(Unwritable::NotBegun), ended(one, date(2026, 12, 15)));
    }

    #[test]
    fn a_relationship_without_a_period_ends_too() {
        let ended = ended(stored(None), DAY).expect("ended");
        let period = ended.time_validity.expect("a period");
        assert_eq!(Some(super::day(DAY)), period.upper);
        assert!(period.lower_unbounded && !period.upper_unbounded && !period.upper_included);
    }
}
