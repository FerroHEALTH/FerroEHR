// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient's card: the name, date of birth and sex a patient list shows.
//!
//! The card of a `PERSON` of the patient template is read at the paths of
//! `[authz.party_binding.patient]`, and a search by name and date of birth
//! matches the same paths, compiled, in the party store. A `PERSON` of any
//! other template gives the name its identities hold (`super::name`).
//!
//! The name is a `DV_TEXT` in `identities` and the date of birth and the sex
//! are data values in `details` (RM demographic
//! `master02-demographic_package.adoc` §Names and Addresses, §Party
//! Identification); which `ELEMENT` holds each is the template's. No openEHR
//! spec governs which values a list shows: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the stored canonical party body \
              the card is read from"
)]

use std::fmt;

use serde_json::Value;

use super::derive::select;
use super::name::{self, LegalPurposes};
use super::{SelectorError, Step, TEXT, compile, parse};
use crate::templates::identity::canonical_key;
use crate::versioning::tree::Tree;

/// The SQL/JSON filter that keeps a `DV_DATE`.
const DATE: &str = " ? (@._type == \"DV_DATE\")";

/// One card path: its steps, and its SQL/JSON form with the node ids as
/// variables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CardPath {
    /// The parsed steps.
    steps: Vec<Step>,
    /// The compiled SQL/JSON path, filtered to the value's types.
    json_path: String,
    /// The compiled path's variables, as a JSON object text.
    variables: String,
    /// The RM types the value may be.
    types: &'static [&'static str],
}

impl CardPath {
    /// The card path `path` of a value of `types`, compiled with `filter`.
    fn new(
        path: &str,
        filter: &str,
        types: &'static [&'static str],
    ) -> Result<Self, SelectorError> {
        let (Some(steps), Some((json_path, variables))) = (parse(path), compile(path, filter))
        else {
            return Err(SelectorError::Path {
                path: path.to_owned(),
            });
        };
        Ok(Self {
            steps,
            json_path,
            variables,
            types,
        })
    }

    /// The text of the first value of the path's types in `body`, trimmed,
    /// when it is not empty.
    fn first(&self, body: &Value) -> Option<String> {
        self.first_at(body, &self.steps)
    }

    /// The name at the path in `body`: of several identities the path names,
    /// the one a person is shown under ([`name::chosen`]).
    ///
    /// # Errors
    /// [`Untold`] when the identities hold a name that cannot be told.
    fn name(&self, body: &Value, legal: &LegalPurposes) -> Result<Option<String>, Untold> {
        match self.steps.split_at_checked(1) {
            Some((identity, rest)) if identity.iter().any(|s| s.attribute == "identities") => {
                let Some(shown) = name::chosen(select(body, identity), legal)? else {
                    return Ok(None);
                };
                match self.first_at(shown, rest) {
                    None if !name::held(shown).is_empty() => Err(Untold::Parts),
                    name => Ok(name),
                }
            }
            _ => Ok(self.first(body)),
        }
    }

    /// The text of the first value of the path's types `steps` select in
    /// `node`, trimmed, when it is not empty.
    fn first_at(&self, node: &Value, steps: &[Step]) -> Option<String> {
        select(node, steps)
            .into_iter()
            .filter(|value| {
                value
                    .get_text("_type")
                    .is_some_and(|rm_type| self.types.contains(&rm_type.as_ref()))
            })
            .find_map(|value| value.get_text("value"))
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
    }

    /// The compiled form a statement binds.
    fn json(&self) -> JsonPath<'_> {
        JsonPath {
            path: &self.json_path,
            variables: &self.variables,
        }
    }
}

/// The paths of the card's three values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct CardPaths {
    /// The name, a `DV_TEXT` or `DV_CODED_TEXT`.
    name: Option<CardPath>,
    /// The date of birth, a `DV_DATE`.
    birth_date: Option<CardPath>,
    /// The sex, a `DV_CODED_TEXT` or `DV_TEXT`.
    sex: Option<CardPath>,
}

impl CardPaths {
    /// The card paths of `name`, `birth_date` and `sex`.
    ///
    /// # Errors
    /// [`SelectorError::Path`] naming the first path that does not parse.
    pub(super) fn new(
        name: Option<&str>,
        birth_date: Option<&str>,
        sex: Option<&str>,
    ) -> Result<Self, SelectorError> {
        const TEXTS: &[&str] = &["DV_TEXT", "DV_CODED_TEXT"];
        Ok(Self {
            name: name
                .map(|path| CardPath::new(path, TEXT, TEXTS))
                .transpose()?,
            birth_date: birth_date
                .map(|path| CardPath::new(path, DATE, &["DV_DATE"]))
                .transpose()?,
            sex: sex
                .map(|path| CardPath::new(path, TEXT, TEXTS))
                .transpose()?,
        })
    }

    /// The card of `body`, each value the first its path selects.
    pub(super) fn read(&self, body: &Value, legal: &LegalPurposes) -> PatientCard {
        let first = |path: &Option<CardPath>| path.as_ref().and_then(|path| path.first(body));
        PatientCard {
            birth_date: first(&self.birth_date),
            sex: first(&self.sex),
            ..PatientCard::named(match &self.name {
                Some(path) => path.name(body, legal),
                None => name::of_identities(body, legal),
            })
        }
    }

    /// What a search of the patients of `template` matches against.
    pub(super) fn search<'a>(&'a self, template: &'a str) -> PatientSearch<'a> {
        PatientSearch {
            template,
            name: self.name.as_ref().map(CardPath::json),
            birth_date: self.birth_date.as_ref().map(CardPath::json),
        }
    }
}

/// The card of `body`, the stored text of a `PERSON`: at the paths of
/// `mapped` when its template is the one they are of, a canonical template
/// id, and else the name its identities hold; `legal` marks the identity
/// shown of several.
pub(super) fn read_stored(
    mapped: Option<(&str, &CardPaths)>,
    legal: &LegalPurposes,
    body: &str,
) -> Result<PatientCard, serde_json::Error> {
    Ok(read(mapped, legal, &serde_json::from_str(body)?))
}

/// The card of `body`, a `PERSON`, as [`read_stored`] reads its text.
pub(super) fn read(
    mapped: Option<(&str, &CardPaths)>,
    legal: &LegalPurposes,
    body: &Value,
) -> PatientCard {
    let template = body
        .pointer("/archetype_details/template_id/value")
        .and_then(Value::as_str)
        .map(canonical_key);
    match mapped {
        Some((of, paths)) if template.as_deref() == Some(of) => paths.read(body, legal),
        _ => PatientCard::named(name::of_identities(body, legal)),
    }
}

/// A compiled SQL/JSON path and its variables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonPath<'a> {
    /// The path, filtered to the value's types.
    pub path: &'a str,
    /// The node ids it names, as a JSON object text.
    pub variables: &'a str,
}

/// What a search of the patients matches against: the patient template and
/// the compiled paths of the name and the date of birth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatientSearch<'a> {
    /// The canonical id of the patient template.
    pub template: &'a str,
    /// The name's path, when the mapping names one.
    pub name: Option<JsonPath<'a>>,
    /// The date of birth's path, when the mapping names one.
    pub birth_date: Option<JsonPath<'a>>,
}

/// Why a `PERSON` that holds a name is shown without one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Untold {
    /// It holds several names, and not exactly one is marked as the legal one.
    Several,
    /// Its name is in parts, and no text holds the whole.
    Parts,
}

/// What a patient list shows of one patient; a value its `PERSON` does not
/// carry is `None`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PatientCard {
    /// The name.
    pub name: Option<String>,
    /// Why the name is absent, when the `PERSON` holds one.
    pub untold: Option<Untold>,
    /// The date of birth, as the `DV_DATE` carries it.
    pub birth_date: Option<String>,
    /// The sex, the text of its data value.
    pub sex: Option<String>,
}

impl PatientCard {
    /// The card of `name` alone.
    fn named(name: Result<Option<String>, Untold>) -> Self {
        let (name, untold) = match name {
            Ok(name) => (name, None),
            Err(untold) => (None, Some(untold)),
        };
        Self {
            name,
            untold,
            ..Self::default()
        }
    }
}

impl fmt::Debug for PatientCard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PatientCard")
            .field("name", &self.name.is_some())
            .field("untold", &self.untold)
            .field("birth_date", &self.birth_date.is_some())
            .field("sex", &self.sex.is_some())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn paths() -> CardPaths {
        CardPaths::new(
            Some("/identities[id6]/details[id7]/items[id8]"),
            Some("/details[id2]/items[id4]"),
            Some("/details[id2]/items[id5]"),
        )
        .expect("the paths parse")
    }

    /// The card of `body` under the default legal purposes.
    fn read(body: &Value) -> PatientCard {
        paths().read(body, &LegalPurposes::default())
    }

    fn element(node: &str, value: &Value) -> Value {
        json!({ "_type": "ELEMENT", "archetype_node_id": node, "value": value })
    }

    #[test]
    fn the_card_reads_each_value_at_its_path() {
        let body = json!({
            "_type": "PERSON",
            "details": { "_type": "ITEM_TREE", "archetype_node_id": "id2", "items": [
                element("id4", &json!({ "_type": "DV_DATE", "value": "1971-03-04" })),
                element("id5", &json!({ "_type": "DV_CODED_TEXT", "value": "Female",
                    "defining_code": { "code_string": "F" } })),
            ] },
            "identities": [{ "_type": "PARTY_IDENTITY", "archetype_node_id": "id6",
                "details": { "_type": "ITEM_TREE", "archetype_node_id": "id7", "items": [
                    element("id8", &json!({ "_type": "DV_TEXT", "value": " Ada Example " })),
                ] } }]
        });
        let card = read(&body);
        assert_eq!(card.name.as_deref(), Some("Ada Example"));
        assert_eq!(card.birth_date.as_deref(), Some("1971-03-04"));
        assert_eq!(card.sex.as_deref(), Some("Female"));
    }

    #[test]
    fn of_several_names_at_the_path_the_legal_one_is_read() {
        let identity = |purpose: &str, name: &str| {
            json!({ "_type": "PARTY_IDENTITY", "archetype_node_id": "id6",
                "name": { "_type": "DV_TEXT", "value": purpose },
                "details": { "_type": "ITEM_TREE", "archetype_node_id": "id7", "items": [
                    element("id8", &json!({ "_type": "DV_TEXT", "value": name })),
                ] } })
        };
        let maiden = identity("Maiden name", "Ada Proef");
        let legal = json!({ "identities": [maiden, identity("Legal name", "Ada Example")] });
        assert_eq!(read(&legal).name.as_deref(), Some("Ada Example"));
        let untold = json!({ "identities": [maiden, identity("Other name", "Ada Example")] });
        let card = read(&untold);
        assert_eq!((card.name, card.untold), (None, Some(Untold::Several)));
        let mut parts = identity("Legal name", "Ada");
        parts["details"]["items"][0]["archetype_node_id"] = json!("id9");
        let card = read(&json!({ "identities": [parts] }));
        assert_eq!((card.name, card.untold), (None, Some(Untold::Parts)));
    }

    #[test]
    fn a_value_of_the_wrong_type_or_absent_is_none() {
        let body = json!({
            "_type": "PERSON",
            "details": { "_type": "ITEM_TREE", "archetype_node_id": "id2", "items": [
                element("id4", &json!({ "_type": "DV_TEXT", "value": "the fourth of March" })),
            ] }
        });
        assert_eq!(read(&body), PatientCard::default());
    }

    #[test]
    fn a_search_carries_the_compiled_name_and_birth_date_paths() {
        let paths = paths();
        let search = paths.search("openehr-demographic-person.patient.v3.0.0");
        let name = search.name.expect("a name path");
        assert!(name.path.ends_with(TEXT), "{}", name.path);
        assert!(name.variables.contains("id8"), "{}", name.variables);
        let date_path = search.birth_date.expect("a birth date path").path;
        assert!(
            date_path.ends_with(DATE),
            "the path ends at the date's value"
        );
    }

    #[test]
    fn a_path_that_does_not_parse_is_refused() {
        assert!(CardPaths::new(None, Some("details[id2]"), None).is_err());
    }

    #[test]
    fn the_debug_form_names_no_value() {
        let card = PatientCard {
            name: Some("Ada Example".to_owned()),
            birth_date: Some("1971-03-04".to_owned()),
            ..PatientCard::default()
        };
        let shown = format!("{card:?}");
        assert!(!shown.contains("Ada") && !shown.contains("1971"), "{shown}");
    }
}
