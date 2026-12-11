// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The demo death record (#7511): a report composition holding one death
//! summary, with the date, place and age at death, and at most one cause of
//! death in free text.
//!
//! The RM records no death on `EHR_STATUS` or `PERSON` (demographic IM
//! 2.2.10), so the seed records each death as a composition. No CKM template
//! carries the death summary's age at death, so FerroEHR authors this one.

use indexmap::IndexMap;
use openehr_base::v1_3::base_types::identification::archetype_id::ArchetypeId;
use openehr_base::v1_3::base_types::identification::template_id::TemplateId;
use openehr_base::v1_3::base_types::identification::terminology_id::TerminologyId;
use openehr_base::v1_3::base_types::terminology::code_phrase::CodePhrase;
use openehr_its::opt14::types::{Intervalofinteger, ResourceDescription, ResourceDescriptionItem};
use openehr_its::opt14_writer::{ArchetypeUse, SlotFill, TemplateDefinition};

/// The file the template is written to.
pub(crate) const FILE: &str = "demo-death.opt";

/// The template's id, which every death composition names.
const TEMPLATE_ID: &str = "FerroEHR demo death record";

/// The root composition.
const REPORT: &str = "openEHR-EHR-COMPOSITION.report.v1";

/// The death summary, with the age at death (`at0054`).
const DEATH_SUMMARY: &str = "openEHR-EHR-EVALUATION.death_summary.v1";

/// The cause of death.
const CAUSE_OF_DEATH: &str = "openEHR-EHR-EVALUATION.cause_of_death.v1";

/// The archetypes the template names.
pub(crate) const ARCHETYPES: [&str; 3] = [REPORT, DEATH_SUMMARY, CAUSE_OF_DEATH];

/// English, the language of the template and of each archetype it names.
fn english() -> CodePhrase {
    CodePhrase {
        terminology_id: TerminologyId {
            value: "ISO_639-1".to_owned(),
        },
        code_string: "en".to_owned(),
        preferred_term: None,
    }
}

/// The occurrences `lower..upper`.
fn between(lower: i32, upper: i32) -> Intervalofinteger {
    Intervalofinteger {
        lower_included: Some(true),
        upper_included: Some(true),
        lower_unbounded: false,
        upper_unbounded: false,
        lower: Some(lower),
        upper: Some(upper),
    }
}

/// `id` placed in the open `content` of the report, `lower..upper` times.
fn content(id: &str, lower: i32, upper: i32) -> SlotFill {
    SlotFill {
        path: "/content".to_owned(),
        occurrences: Some(between(lower, upper)),
        filler: ArchetypeUse::new(ArchetypeId {
            value: id.to_owned(),
        }),
    }
}

/// Who wrote the template and what it is for.
fn description() -> ResourceDescription {
    ResourceDescription {
        original_author: IndexMap::from([("organisation".to_owned(), "Cadasto B.V.".to_owned())]),
        other_contributors: Vec::new(),
        lifecycle_state: "Initial".to_owned(),
        resource_package_uri: None,
        other_details: None,
        details: vec![ResourceDescriptionItem {
            language: english(),
            purpose: "Records a demo patient's death in the FerroEHR sandbox: the death \
                      summary, with the date, place and age at death, and the cause of death \
                      in free text."
                .to_owned(),
            keywords: vec!["death".to_owned(), "demo".to_owned()],
            use_: Some(
                "Synthetic demo data for app developers; every record made with it is made up."
                    .to_owned(),
            ),
            misuse: Some("Not for recording a real person's death.".to_owned()),
            copyright: None,
            original_resource_uri: None,
            other_details: None,
        }],
        parent_resource: None,
    }
}

/// The template definition.
pub(crate) fn definition() -> TemplateDefinition {
    let mut root = ArchetypeUse::new(ArchetypeId {
        value: REPORT.to_owned(),
    });
    root.fills = vec![content(DEATH_SUMMARY, 1, 1), content(CAUSE_OF_DEATH, 0, 1)];
    TemplateDefinition {
        template_id: TemplateId {
            value: TEMPLATE_ID.to_owned(),
        },
        concept: TEMPLATE_ID.to_owned(),
        language: english(),
        description: Some(description()),
        uid: None,
        root,
    }
}
