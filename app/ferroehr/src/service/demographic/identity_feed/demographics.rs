// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The name, the date of birth and the administrative sex the feed announces,
//! written where a patient's `PERSON` holds none.
//!
//! By default they are dropped as a message is read: who the patient behind a
//! pseudonym is belongs to the index. `[pix] demographics` keeps the three, and
//! nothing else of the `Patient`, for a patient with a pseudonym of the clinical
//! domain. What somebody wrote in a `PERSON` is never changed, a null flavour
//! included. The sex is written as the code the template itself binds to the FHIR
//! `administrative-gender` stated (openEHR AM, ADL2 `master07.13-adl_terminology.adoc`
//! §`Term_bindings` Sub-section), and not at all where it binds none (#8369).
//! No specification governs these rules: our own design (#8337, PMIR
//! 1.6.0 §2:3.93.4.1.3).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the stored canonical party body the \
              values are written into"
)]

use std::fmt;

use ihe_iti::pmir::demographics::{self, Name, NameUse};
use openehr_rm::prelude::DvDate;
use secrecy::{ExposeSecret as _, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::binding::person::PatientSection;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::service::demographic::mapped_write::elements;
use crate::templates::identity::canonical_key;

/// The FHIR R4 code system of `Patient.gender`.
const ADMINISTRATIVE_GENDER: &str = "http://hl7.org/fhir/administrative-gender";

/// What a message states of who a patient is, as it is stored until applied.
///
/// `Debug` shows which of them are stated, never a value.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Demographics {
    /// The name, written out.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// The date of birth: a year, a month or a day.
    #[serde(skip_serializing_if = "Option::is_none")]
    birth_date: Option<String>,
    /// The administrative sex, a code of [`ADMINISTRATIVE_GENDER`].
    #[serde(skip_serializing_if = "Option::is_none")]
    sex: Option<String>,
}

impl fmt::Debug for Demographics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Demographics")
            .field("name", &self.name.is_some())
            .field("birth_date", &self.birth_date.is_some())
            .field("sex", &self.sex.is_some())
            .finish()
    }
}

impl Demographics {
    /// What `announced` states; `None` when it states none of them.
    pub(super) fn read(announced: &demographics::Demographics) -> Option<Self> {
        let read = Self {
            name: name(announced.names()),
            birth_date: announced
                .birth_date()
                .map(|date| date.expose_secret().trim().to_owned())
                .filter(|date| is_date(date)),
            sex: announced.gender().map(|gender| gender.code().to_owned()),
        };
        (read != Self::default()).then_some(read)
    }
}

/// The name a patient is known by: the official one, else the usual one, else
/// the one that says no use; `None` when several differ, since the message does
/// not tell which one holds now.
fn name(names: &[Name]) -> Option<String> {
    [Some(NameUse::Official), Some(NameUse::Usual), None]
        .into_iter()
        .find_map(|usage| {
            let mut written: Vec<String> = names
                .iter()
                .filter(|name| name.usage() == usage)
                .map(written)
                .filter(|name| !name.is_empty())
                .collect();
            written.sort();
            written.dedup();
            (!written.is_empty()).then_some(written)
        })
        .and_then(|written| <[String; 1]>::try_from(written).ok())
        .map(|[name]| name)
}

/// `name` in full: its text, or else its parts in the order FHIR lists them for
/// display, each run of white space as one space.
fn written(name: &Name) -> String {
    let parts: Vec<&SecretString> = match name.text() {
        Some(text) => vec![text],
        None => name
            .prefix()
            .iter()
            .chain(name.given())
            .chain(name.family())
            .chain(name.suffix())
            .collect(),
    };
    parts
        .into_iter()
        .flat_map(|part| part.expose_secret().split_whitespace())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether `text` is a FHIR `date`, a year, a month or a day, that exists; a
/// `DV_DATE` takes each of the three.
fn is_date(text: &str) -> bool {
    let whole = match text.len() {
        4 => format!("{text}-01-01"),
        7 => format!("{text}-01"),
        10 => text.to_owned(),
        _ => return false,
    };
    whole.parse::<jiff::civil::Date>().is_ok()
}

/// Where the patient `PERSON` holds the values, by `[pix] demographics`.
#[derive(Debug)]
pub(in crate::service) struct Places {
    patient: PatientSection,
}

impl FerroEhrService {
    /// This service writing the name, the date of birth and the sex the PMIR
    /// feed announces at the paths `patient` maps, where a `PERSON` holds none.
    #[must_use]
    pub fn with_pmir_demographics(mut self, patient: &PatientSection) -> Self {
        self.pmir_demographics = Some(std::sync::Arc::new(Places {
            patient: patient.clone(),
        }));
        self
    }

    /// The values of `stated` that `body`, a `PERSON` of `template`, has a place
    /// for and holds nothing at, each with its path.
    ///
    /// None for a `PERSON` of another template than the mapped one, whose places
    /// nobody named.
    ///
    /// # Errors
    /// [`ServiceError`] when the stored body or the template does not read.
    pub(super) async fn unheld(
        &self,
        template: &str,
        body: &Value,
        stated: &Demographics,
    ) -> Result<Vec<(String, Value)>, ServiceError> {
        let Some(patient) = self.pmir_demographics.as_deref().map(|p| &p.patient) else {
            return Ok(Vec::new());
        };
        if canonical_key(template) != canonical_key(&patient.template_id) {
            return Ok(Vec::new());
        }
        let free =
            |path: &Option<String>| path.clone().filter(|path| elements(body, path).is_empty());
        let mut values = Vec::new();
        if let Some(name) = &stated.name
            && let Some(path) = free(&patient.name)
            && !is_named(body)
        {
            let text = crate::versioning::audit::dv_text(name);
            values.push((path, openehr_its::json::to_canonical_value(&text)));
        }
        if let Some(date) = &stated.birth_date
            && let Some(path) = free(&patient.birth_date)
        {
            let date = DvDate {
                normal_status: None,
                normal_range: None,
                other_reference_ranges: None,
                magnitude_status: None,
                accuracy: None,
                value: date.clone(),
            };
            values.push((path, openehr_its::json::to_canonical_value(&date)));
        }
        if let Some(sex) = &stated.sex
            && let Some(path) = free(&patient.sex)
            && let Some(coded) = self
                .mapped_bound_value(&patient.template_id, &path, (ADMINISTRATIVE_GENDER, sex))
                .await?
        {
            values.push((path, coded));
        }
        Ok(values)
    }
}

/// Whether the identities of the patient `PERSON` `body` hold a name, one in
/// parts included. Of several identities nobody says which one a name belongs
/// in, so they count as named.
fn is_named(body: &Value) -> bool {
    match body.get("identities").and_then(Value::as_array) {
        Some(identities) => match identities.as_slice() {
            [] => false,
            [only] => only.get("details").is_some_and(holds_text),
            _ => true,
        },
        None => false,
    }
}

/// Whether an `ELEMENT` in the structure `node` holds a text.
fn holds_text(node: &Value) -> bool {
    let of_element = node.get("value").is_some_and(|value| {
        let text = |member: &str| value.get(member).and_then(Value::as_str);
        matches!(text("_type"), Some("DV_TEXT" | "DV_CODED_TEXT"))
            && text("value").is_some_and(|text| !text.trim().is_empty())
    });
    // RM data_structures: an ITEM_TREE, ITEM_LIST and CLUSTER hold `items`, an ITEM_SINGLE
    // an `item` and an ITEM_TABLE `rows`.
    of_element
        || ["items", "item", "rows"]
            .iter()
            .filter_map(|attribute| node.get(attribute))
            .any(|held| match held {
                Value::Array(nodes) => nodes.iter().any(holds_text),
                node => holds_text(node),
            })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use fhir_types::codec::{Json as _, Object, Path};
    use fhir_types::r4::patient::Patient;
    use ihe_iti::pmir::feed::PatientIdentity;

    use super::*;

    /// What a `Patient` with the members `stated` is read as.
    fn read(stated: &Value) -> Option<Demographics> {
        let mut patient = json!({ "resourceType": "Patient", "id": "p-1", "active": true });
        if let (Some(patient), Some(stated)) = (patient.as_object_mut(), stated.as_object()) {
            patient.extend(stated.clone());
        }
        let object: Object = serde_json::from_str(&patient.to_string()).expect("an object");
        let patient =
            Patient::from_json(&object, &mut Path::root("Patient")).expect("a FHIR Patient");
        let identity = PatientIdentity::read(0, &patient).expect("an identity");
        Demographics::read(identity.demographics())
    }

    fn named(names: &Value) -> Option<String> {
        read(&json!({ "name": names }))?.name
    }

    #[test]
    fn a_name_is_its_text_or_else_its_parts() {
        let text = json!([{ "text": " Ada  Voorbeeld ", "family": "Other" }]);
        assert_eq!(named(&text).as_deref(), Some("Ada Voorbeeld"));
        let parts = json!([{ "given": ["Ada", "Bea"], "family": "van Voorbeeld",
            "prefix": ["dr."], "suffix": ["jr."] }]);
        assert_eq!(
            named(&parts).as_deref(),
            Some("dr. Ada Bea van Voorbeeld jr.")
        );
    }

    #[test]
    fn the_official_name_goes_before_the_usual_one() {
        let both = json!([{ "text": "Bare" }, { "use": "usual", "text": "Usual" },
            { "use": "official", "text": "Official" }]);
        assert_eq!(named(&both).as_deref(), Some("Official"));
        let usual = json!([{ "text": "Bare" }, { "use": "usual", "text": "Usual" }]);
        assert_eq!(named(&usual).as_deref(), Some("Usual"));
    }

    #[test]
    fn a_name_that_is_not_the_persons_own_now_is_none() {
        for usage in ["old", "maiden", "nickname", "anonymous", "temp"] {
            assert_eq!(named(&json!([{ "use": usage, "text": "Other" }])), None);
        }
    }

    #[test]
    fn two_different_names_of_one_use_are_none() {
        let two =
            json!([{ "use": "official", "text": "One" }, { "use": "official", "text": "Two" }]);
        assert_eq!(named(&two), None);
        let same =
            json!([{ "use": "official", "text": "One" }, { "use": "official", "text": "One" }]);
        assert_eq!(named(&same).as_deref(), Some("One"));
    }

    #[test]
    fn a_date_of_birth_may_be_a_year_or_a_month() {
        for date in ["1971", "1971-03", "1971-03-04"] {
            assert!(is_date(date), "{date}");
        }
        for date in ["", "71", "1971-13", "1971-02-30", "1971-3-04", "1971/03/04"] {
            assert!(!is_date(date), "{date}");
        }
    }

    #[test]
    fn a_person_is_named_by_any_text_of_its_identity() {
        let identity = |texts: &[&str]| {
            let items: Vec<Value> = texts
                .iter()
                .map(|text| json!({ "_type": "ELEMENT", "value": { "_type": "DV_TEXT", "value": text } }))
                .collect();
            json!({ "_type": "PARTY_IDENTITY", "details": { "_type": "ITEM_TREE",
                "items": [{ "_type": "CLUSTER", "items": items }] } })
        };
        let person = |identities: &[Value]| json!({ "_type": "PERSON", "identities": identities });
        assert!(!is_named(&json!({ "_type": "PERSON" })));
        assert!(!is_named(&person(&[identity(&[" "])])));
        assert!(is_named(&person(&[identity(&["Ada", "Voorbeeld"])])));
        assert!(is_named(&person(&[identity(&[]), identity(&[])])));
    }

    #[test]
    fn a_patient_who_states_none_of_them_states_nothing() {
        assert_eq!(read(&json!({ "telecom": [{ "value": "000" }] })), None);
    }

    #[test]
    fn debug_names_no_value() {
        let stated = read(
            &json!({ "name": [{ "text": "Ada Voorbeeld" }], "birthDate": "1971-03-04",
            "gender": "female" }),
        );
        let shown = format!("{stated:?}");
        for value in ["Ada", "1971", "female"] {
            assert!(!shown.contains(value), "{shown}");
        }
    }
}
