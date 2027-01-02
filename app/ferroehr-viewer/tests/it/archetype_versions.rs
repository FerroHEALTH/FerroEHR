// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The versions of an archetype each clinical list of a record asks for, held
//! to the versions the published templates of the corpus use.
//!
//! Another version can give a node another meaning, as `at0064` of
//! `openEHR-EHR-EVALUATION.adverse_reaction_risk` has in versions 1 and 2, so a
//! list names the versions it reads.

use std::collections::BTreeSet;
use std::path::Path;

use app::cdr::filed::{ALLERGIES, MEDICATION, PROBLEMS, STATED};
use app::cdr::record::{RESULTS, STEPS, VITALS};

/// The drafts a template of the corpus uses and no list reads, as the book says.
const UNREAD: [&str; 2] = [
    "openEHR-EHR-EVALUATION.problem_diagnosis.v0",
    "openEHR-EHR-OBSERVATION.laboratory_test_result.v0",
];

/// The ids of the entry archetypes `text` names, each up to its major version.
fn entries(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for (at, prefix) in text.match_indices("openEHR-EHR-") {
        let id: String = text
            .get(at..)
            .unwrap_or_default()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .collect();
        let mut parts = id.split('.');
        let (Some(root), Some(concept), Some(version)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let entry = ["OBSERVATION", "INSTRUCTION", "EVALUATION", "ACTION"]
            .iter()
            .any(|kind| root.strip_prefix(prefix) == Some(kind));
        if entry {
            found.insert(format!("{root}.{concept}.{version}"));
        }
    }
    found
}

/// The archetype `id` names, without its version.
fn concept(id: &str) -> &str {
    id.rsplit_once('.').map_or(id, |(concept, _)| concept)
}

#[test]
fn every_version_a_published_template_uses_is_read_or_named_as_unread() {
    let read: BTreeSet<String> = [PROBLEMS, MEDICATION, ALLERGIES, STATED, RESULTS, STEPS]
        .into_iter()
        .chain(VITALS.iter().map(|(_, aql)| aql.as_str()))
        .flat_map(entries)
        .collect();
    let concepts: BTreeSet<&str> = read.iter().map(|id| concept(id)).collect();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/templates/ckm");
    let mut unread = BTreeSet::new();
    for folder in [folder.clone(), folder.join("full")] {
        for file in std::fs::read_dir(folder).expect("the corpus holds the templates") {
            let path = file.expect("an entry of the folder").path();
            if path.extension().is_some_and(|ending| ending == "opt") {
                let text = std::fs::read_to_string(&path).expect("the template is text");
                unread.extend(
                    entries(&text)
                        .into_iter()
                        .filter(|id| concepts.contains(concept(id)) && !read.contains(id)),
                );
            }
        }
    }
    let named: BTreeSet<String> = UNREAD.map(str::to_owned).into();
    assert_eq!(named, unread, "the versions in use that no list reads");
}
