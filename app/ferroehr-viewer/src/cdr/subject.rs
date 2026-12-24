// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom an entry is about, as the viewer's own queries ask it.

/// The AQL condition that the entry `alias` is about the patient.
///
/// A record can hold an entry about a foetus, a donor or a family member
/// (RM 1.2.0 `ENTRY.subject`). The patient's has a `PARTY_SELF`
/// (`ENTRY.subject_is_self`), or a relationship coded `0`, "self", in
/// openEHR's own `subject relationship` group. The query builder writes the
/// same condition (`resources/js/lib/build.ts`).
#[must_use]
pub fn of_the_patient(alias: &str) -> String {
    let relationship = format!("{alias}/subject/relationship/defining_code");
    format!(
        "({alias}/subject_is_self = true OR ({relationship}/terminology_id/value = 'openehr' \
         AND {relationship}/code_string = '0'))"
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::of_the_patient;

    #[test]
    fn the_builder_writes_the_same_condition() {
        let written: BTreeMap<String, String> =
            serde_json::from_str(include_str!("../../tests/fixtures/built-queries.json"))
                .expect("the queries by their case");
        let query = written
            .get("probe: one of two entries")
            .expect("a case of one entry");
        let condition = of_the_patient("o");
        assert!(query.contains(&condition), "{condition}\n{query}");
    }
}
