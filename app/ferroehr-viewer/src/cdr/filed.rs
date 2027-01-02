// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The lists of a record whose entries say under which headings they stand.
//!
//! An author files an entry under a section, and the heading can carry the
//! meaning: a diagnosis under "Past History of Illnesses" is no current one
//! (RM 1.2.0 `ehr`, `SECTION`). AQL answers no node above the one it names, so
//! each list is asked twice: every entry, and every entry with each section
//! around it. The two are joined by what the page shows of an entry, so two
//! entries that could be exchanged unseen are the only ones that can be.

use std::collections::BTreeMap;

use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::data_types::text::code_phrase::CodePhrase;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use uuid::Uuid;

use crate::cdr::parties::text_of;
use crate::cdr::query::Scope;
use crate::cdr::record::{Entries, Entry, MOST};
use crate::cdr::{Cdr, CdrError, Credential};

/// The most pairs of an entry and a section one list is read with.
const MOST_PAIRS: usize = 1000;

/// Writes a list of the entries of one archetype, newest first, and the same
/// list with each section around an entry, of the same cells.
macro_rules! listed {
    ($(#[$doc:meta])* $list:ident, $sections:ident, $alias:literal, $class:literal, [$($cell:literal),+ $(,)?]) => {
        $(#[$doc])*
        pub const $list: &str = concat!(
            "SELECT c/uid/value, v/lifecycle_state/defining_code/code_string, ", $alias, "/subject", $(", ", $cell,)+
            " FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c CONTAINS ", $class,
            " WHERE e/ehr_id/value = $ehr_id",
            " ORDER BY c/context/start_time/value DESC LIMIT 201"
        );
        #[doc = concat!("The entries of [`", stringify!($list), "`], one row for each section around one, whose name closes the row.")]
        pub const $sections: &str = concat!(
            "SELECT c/uid/value, v/lifecycle_state/defining_code/code_string, ", $alias, "/subject", $(", ", $cell,)+
            ", s/name FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c CONTAINS SECTION s CONTAINS ", $class,
            " WHERE e/ehr_id/value = $ehr_id",
            " ORDER BY c/context/start_time/value DESC LIMIT 1001"
        );
    };
}

listed!(
    /// The record's problems and diagnoses, newest first.
    ///
    /// Each comes with its code, onset, severity and date of resolution and the
    /// composer who recorded it (`openEHR-EHR-EVALUATION.problem_diagnosis.v1`:
    /// `at0002`, `at0077`, `at0005` and `at0030`). What its status says closes the
    /// row, from `openEHR-EHR-CLUSTER.problem_qualifier` in either version:
    /// current or past (`at0060`), active or inactive (`at0003`), the phase of its
    /// resolution (`at0083`), the state of the diagnosis (`at0004`) and its remission
    /// (`at0089`).
    PROBLEMS,
    PROBLEM_SECTIONS,
    "p",
    "EVALUATION p[openEHR-EHR-EVALUATION.problem_diagnosis.v1]",
    [
        "p/data[at0001]/items[at0002]/value/value",
        "p/data[at0001]/items[at0002]/value/defining_code/terminology_id/value",
        "p/data[at0001]/items[at0002]/value/defining_code/code_string",
        "p/data[at0001]/items[at0077]/value/value",
        "p/data[at0001]/items[at0005]/value/value",
        "c/composer",
        "p/data[at0001]/items[at0030]/value/value",
        "p/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v1]/items[at0060]/value/defining_code/code_string",
        "p/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v1]/items[at0003]/value/defining_code/code_string",
        "p/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v1]/items[at0083]/value/defining_code/code_string",
        "p/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v1]/items[at0004]/value/defining_code/code_string",
        "p/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v1]/items[at0089]/value/defining_code/code_string",
        "p/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0060]/value/defining_code/code_string",
        "p/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0003]/value/defining_code/code_string",
        "p/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0083]/value/defining_code/code_string",
        "p/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0004]/value/defining_code/code_string",
        "p/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0089]/value/defining_code/code_string",
    ]
);

listed!(
    /// The record's medication orders, newest first.
    ///
    /// Each comes with its directions, route, start and stop and the composer
    /// who ordered it (`openEHR-EHR-INSTRUCTION.medication_order`: `at0070`,
    /// `at0009`, `at0091`, and `at0012` and `at0013` of the order details
    /// `at0113`). Its name, its `INSTRUCTION.expiry_time` and its
    /// `INSTRUCTION.narrative` close the row (RM 1.2.0 `ehr`, Entry package).
    /// Versions 0 to 3 of the archetype keep each of them in the same place.
    MEDICATION,
    MEDICATION_SECTIONS,
    "i",
    "INSTRUCTION i[openEHR-EHR-INSTRUCTION.medication_order.v0 or openEHR-EHR-INSTRUCTION.medication_order.v1 or openEHR-EHR-INSTRUCTION.medication_order.v2 or openEHR-EHR-INSTRUCTION.medication_order.v3]",
    [
        "i/activities[at0001]/description[at0002]/items[at0070]/value/value",
        "i/activities[at0001]/description[at0002]/items[at0009]/value/value",
        "i/activities[at0001]/description[at0002]/items[at0091]/value/value",
        "i/activities[at0001]/description[at0002]/items[at0113]/items[at0012]/value/value",
        "i/activities[at0001]/description[at0002]/items[at0113]/items[at0013]/value/value",
        "c/composer",
        "i/name/value",
        "i/expiry_time/value",
        "i/narrative/value",
    ]
);

listed!(
    /// The record's allergies and intolerances, newest first.
    ///
    /// Each comes with the manifestation of a reaction and with its status, by
    /// its code and by its text (`openEHR-EHR-EVALUATION.adverse_reaction_risk.v1`:
    /// `at0002`, `at0011` and `at0063`), since a refuted one is no allergy.
    /// Version 2 of the archetype keeps the manifestation in
    /// `openEHR-EHR-CLUSTER.adverse_reaction_event.v1` (`at0006`) and says in an
    /// element of its own whether the allergy is active (`at0130`), so both follow,
    /// around the id that says which version it is. The start of the composition's
    /// context and its commit close the row.
    ALLERGIES,
    ALLERGY_SECTIONS,
    "a",
    "EVALUATION a[openEHR-EHR-EVALUATION.adverse_reaction_risk.v1 or openEHR-EHR-EVALUATION.adverse_reaction_risk.v2]",
    [
        "a/data[at0001]/items[at0002]/value/value",
        "a/data[at0001]/items[at0009]/items[at0011]/value/value",
        "a/data[at0001]/items[at0063]/value/defining_code/code_string",
        "a/data[at0001]/items[at0063]/value/value",
        "a/data[at0001]/items[openEHR-EHR-CLUSTER.adverse_reaction_event.v1]/items[at0006]/value/value",
        "a/archetype_node_id",
        "a/data[at0001]/items[at0130]/value/defining_code/code_string",
        "c/context/start_time/value",
        "v/commit_audit/time_committed/value",
    ]
);

listed!(
    /// The record's statements that something is not there or not known, newest
    /// first.
    ///
    /// Each comes with the id of its archetype, the code of what it excludes
    /// (`openEHR-EHR-EVALUATION.exclusion_global.v1`, the name of `at0002`), its
    /// words (`at0002`), and the comment of an exclusion (`at0011`) or a reason
    /// for the absence (`openEHR-EHR-EVALUATION.absence`, `at0005`). The start of
    /// the composition's context and its commit close the row. Both versions of
    /// the absence keep each of them in the same place, and neither has a code for
    /// what it is about.
    STATED,
    STATED_SECTIONS,
    "n",
    "EVALUATION n[openEHR-EHR-EVALUATION.exclusion_global.v1 or openEHR-EHR-EVALUATION.absence.v1 or openEHR-EHR-EVALUATION.absence.v2]",
    [
        "n/archetype_node_id",
        "n/data[at0001]/items[at0002]/name/defining_code/code_string",
        "n/data[at0001]/items[at0002]/value/value",
        "n/data[at0001]/items[at0011]/value/value",
        "n/data[at0001]/items[at0005]/value/value",
        "c/context/start_time/value",
        "v/commit_audit/time_committed/value",
    ]
);

/// A section around an entry.
#[derive(Clone, PartialEq, Eq)]
pub struct Heading {
    /// Its name, the heading its author wrote.
    pub name: String,
    /// Whether its name is coded as the history of past illness.
    pub past: bool,
}

impl std::fmt::Debug for Heading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Heading")
            .field("past", &self.past)
            .finish_non_exhaustive()
    }
}

/// The LOINC code of a section for the past: "History of Past illness".
///
/// HL7's International Patient Summary gives it to the section of the
/// "conditions the patient suffered in the past" (`Composition-uv-ips`, slice
/// `sectionPastProblems`). A heading's words never decide: "Current & Past
/// Medical History" holds both, and LOINC's own "History of Medication use"
/// (`10160-0`) is that guide's section of the current medication.
const PAST_ILLNESS: (&str, &str) = ("LOINC", "11348-0");

/// Whether `code` is [`PAST_ILLNESS`], whatever version of the terminology it
/// names ("LOINC(2.77)").
fn is_past(code: &CodePhrase) -> bool {
    (code.terminology_id.name(), code.code_string.as_str()) == PAST_ILLNESS
}

/// Whether `name` is coded as the past, by its own code or by a mapping to the
/// same meaning (RM 1.2.0 `data_types`, `TERM_MAPPING.match`).
fn is_of_the_past(name: &DvText) -> bool {
    let (code, mappings) = match name {
        DvText::DvText(plain) => (None, &plain.mappings),
        DvText::DvCodedText(coded) => (Some(&coded.defining_code), &coded.mappings),
    };
    code.is_some_and(is_past)
        || mappings
            .iter()
            .flatten()
            .any(|mapping| mapping.r#match == '=' && is_past(&mapping.target))
}

/// What two rows of the two lists have in common when they are one entry: its
/// composition, whom it is about, and its cells.
type Key = (Option<String>, Option<String>, Vec<Option<String>>);

/// The key of `entry`.
fn key(entry: &Entry) -> Key {
    let mut cells = entry.cells.clone();
    while cells.last().is_some_and(Option::is_none) {
        cells.pop();
    }
    (
        entry.composition.clone(),
        entry
            .subject
            .as_ref()
            .map(openehr_its::json::to_canonical_json),
        cells,
    )
}

/// The headings of the rows of `set`, by the entry each row is of.
///
/// # Errors
/// Returns [`CdrError::Shape`] for a row that does not end in the name of a
/// section.
fn headings(mut set: ResultSet) -> Result<BTreeMap<Key, Vec<Heading>>, CdrError> {
    let mut found = Vec::with_capacity(set.rows.len());
    for row in &mut set.rows {
        let cell = row.pop().ok_or(CdrError::Shape)?;
        let name: DvText = serde_json::from_value(cell).map_err(|_unread| CdrError::Shape)?;
        found.push(Heading {
            name: text_of(&name).to_owned(),
            past: is_of_the_past(&name),
        });
    }
    let mut by_entry: BTreeMap<Key, Vec<Heading>> = BTreeMap::new();
    for (entry, heading) in Entry::about(set)?.iter().zip(found) {
        by_entry.entry(key(entry)).or_default().push(heading);
    }
    Ok(by_entry)
}

/// Tells each of `rows` the headings `by_entry` holds for it. With `whole`
/// false the pairs were cut off, so an entry they do not name stays untold.
///
/// NOTE: our own design: of entries that read alike in every cell, as many as
/// they have headings, each stands under one; else each is told all of them.
fn tell(rows: &mut [Entry], by_entry: &BTreeMap<Key, Vec<Heading>>, whole: bool) {
    let mut alike: BTreeMap<Key, usize> = BTreeMap::new();
    for row in rows.iter() {
        let count = alike.entry(key(row)).or_default();
        *count = count.saturating_add(1);
    }
    let mut seen: BTreeMap<Key, usize> = BTreeMap::new();
    for row in rows {
        let key = key(row);
        let nth = seen.get(&key).copied().unwrap_or_default();
        row.headings = match by_entry.get(&key) {
            None => whole.then(Vec::new),
            Some(found) if found.len() > 1 && alike.get(&key) == Some(&found.len()) => {
                found.get(nth).cloned().map(|one| vec![one])
            }
            Some(found) => Some(found.clone()),
        };
        seen.insert(key, nth.saturating_add(1));
    }
}

impl Cdr {
    /// Reads the list `list` of the EHR `ehr_id`, each entry with the headings
    /// `sections` finds around it, as [`Cdr::clinical`] reads it.
    ///
    /// # Errors
    /// Returns the errors of [`Cdr::clinical`] for either read: an entry whose
    /// headings are not known could be a past one, so the list is not drawn.
    pub async fn filed(
        &self,
        credential: &Credential,
        (list, sections): (&str, &str),
        ehr_id: Uuid,
    ) -> Result<Entries, CdrError> {
        let none = BTreeMap::<&str, String>::new();
        let (mut entries, pairs) = futures::try_join!(
            self.clinical(credential, list, ehr_id, MOST),
            self.query(credential, Scope::Record(ehr_id), sections, &none),
        )?;
        let whole = pairs.rows.len() <= MOST_PAIRS;
        tell(&mut entries.rows, &headings(pairs)?, whole);
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use openehr_query::parser::parse_str;

    use super::*;

    /// A row of the list as the CDR answers it, with `tail` behind its cells.
    fn set(rows: &[(&str, &str)]) -> ResultSet {
        let rows: Vec<String> = rows
            .iter()
            .map(|(name, tail)| {
                format!(r#"["a::x::1","532",{{"_type":"PARTY_SELF"}},"{name}",null{tail}]"#)
            })
            .collect();
        serde_json::from_str(&format!(
            r#"{{"q":"","columns":[],"rows":[{}]}}"#,
            rows.join(",")
        ))
        .expect("a result set")
    }

    /// The headings each entry of `list` is told from `pairs`.
    fn told(
        list: &[(&str, &str)],
        pairs: &[(&str, &str)],
        whole: bool,
    ) -> Vec<Option<Vec<Heading>>> {
        let mut rows = Entry::about(set(list)).expect("the entries");
        tell(
            &mut rows,
            &headings(set(pairs)).expect("the sections"),
            whole,
        );
        rows.into_iter().map(|row| row.headings).collect()
    }

    fn heading(name: &str, past: bool) -> Heading {
        Heading {
            name: name.to_owned(),
            past,
        }
    }

    const PROBLEM_LIST: &str = r#",{"_type":"DV_TEXT","value":"Problem List"}"#;

    #[test]
    fn every_list_and_its_sections_parse() {
        for aql in [
            PROBLEMS,
            PROBLEM_SECTIONS,
            MEDICATION,
            MEDICATION_SECTIONS,
            ALLERGIES,
            ALLERGY_SECTIONS,
            STATED,
            STATED_SECTIONS,
        ] {
            assert!(parse_str(aql).is_ok(), "{aql}");
        }
    }

    #[test]
    fn an_entry_is_told_every_section_around_it() {
        let nested = [
            ("Asthma", PROBLEM_LIST),
            ("Asthma", r#",{"_type":"DV_TEXT","value":"Lungs"}"#),
        ];
        assert_eq!(
            told(&[("Asthma", ""), ("Gout", "")], &nested, true),
            [
                Some(vec![
                    heading("Problem List", false),
                    heading("Lungs", false)
                ]),
                Some(Vec::new()),
            ]
        );
    }

    // International Patient Summary of the corpus: one diagnosis can stand in two sections.
    #[test]
    fn two_entries_that_read_alike_stand_each_under_one_heading() {
        let pairs = [
            ("Asthma", PROBLEM_LIST),
            (
                "Asthma",
                r#",{"_type":"DV_TEXT","value":"Past History of Illnesses"}"#,
            ),
        ];
        assert_eq!(
            told(&[("Asthma", ""), ("Asthma", "")], &pairs, true),
            [
                Some(vec![heading("Problem List", false)]),
                Some(vec![heading("Past History of Illnesses", false)]),
            ]
        );
    }

    #[test]
    fn a_heading_is_of_the_past_by_its_code_alone() {
        let target = |code: &str| {
            format!(
                r#"{{"_type":"CODE_PHRASE","terminology_id":{{"_type":"TERMINOLOGY_ID","value":"LOINC(2.77)"}},"code_string":"{code}"}}"#
            )
        };
        let mapped = |mappings: &[(&str, &str)]| {
            let mappings: Vec<String> = mappings
                .iter()
                .map(|(sign, code)| {
                    format!(
                        r#"{{"_type":"TERM_MAPPING","match":"{sign}","target":{}}}"#,
                        target(code)
                    )
                })
                .collect();
            format!(
                r#",{{"_type":"DV_TEXT","value":"Vroeger","mappings":[{}]}}"#,
                mappings.join(",")
            )
        };
        let coded = |terminology: &str| {
            format!(
                r#",{{"_type":"DV_CODED_TEXT","value":"Vroeger","defining_code":{{"_type":"CODE_PHRASE","terminology_id":{{"_type":"TERMINOLOGY_ID","value":"{terminology}"}},"code_string":"11348-0"}}}}"#
            )
        };
        let plain = |name: &str| format!(r#",{{"_type":"DV_TEXT","value":"{name}"}}"#);
        let cases = [
            (plain("Past History of Illnesses"), false),
            (plain("Current & Past Medical History"), false),
            (coded("LOINC"), true),
            (coded("SNOMED-CT"), false),
            (mapped(&[("=", "11348-0")]), true),
            (mapped(&[(">", "11348-0")]), false),
            (mapped(&[("=", "10160-0")]), false),
            (mapped(&[("=", "10160-0"), ("=", "11348-0")]), true),
        ];
        for (tail, past) in cases {
            let told = told(&[("Asthma", "")], &[("Asthma", tail.as_str())], true);
            let found = told.first().and_then(Option::as_deref);
            assert_eq!(
                found.map(|all| all.iter().map(|one| one.past).collect::<Vec<_>>()),
                Some(vec![past]),
                "{tail}"
            );
        }
    }

    // The names are read whole: a path into their mappings would answer a row per mapping (#8439).
    #[test]
    fn a_section_answers_one_row_an_entry() {
        for aql in [PROBLEM_SECTIONS, MEDICATION_SECTIONS, ALLERGY_SECTIONS] {
            assert!(aql.contains(", s/name FROM "), "{aql}");
        }
    }

    #[test]
    fn a_row_without_the_name_of_a_section_is_refused() {
        assert!(headings(set(&[("Asthma", ",null")])).is_err());
    }

    #[test]
    fn an_entry_the_cut_pairs_do_not_name_stays_untold() {
        assert_eq!(told(&[("Asthma", "")], &[], false), [None]);
    }
}
