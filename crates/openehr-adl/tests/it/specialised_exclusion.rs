// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An attribute excluded in a specialised archetype: `/protocol` and `protocol`
//! inside the redefined root mean the same, the flat parent decides redefine
//! versus add (`ADL2/master09.04-spec_attrib_redef.adoc`), and the flat form
//! keeps the excluded attribute with `existence matches {0}` and no children,
//! which only the operational template removes (`AOM2/master08-validation.adoc`
//! §Flattening).

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]

use openehr_adl::aom::access::complex_attributes;
use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::flatten::flat_form;
use openehr_adl::parse::Dialect;
use openehr_adl::validate::bindings::NoTerminologyResolver;
use openehr_adl::validate::catalogue::Severity;
use openehr_adl::validate::rm::ProductionRmModel;
use openehr_adl::validate::validate_source;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use openehr_am::v2_4::aom2::constraint_model::c_attribute::CAttribute;
use openehr_am::v2_4::aom2::constraint_model::c_complex_object::CComplexObject;
use openehr_base::prelude::MultiplicityInterval;

/// An observation whose optional `protocol` carries a constrained tree.
const PARENT: &str = r#"archetype (adl_version=2.4.0; rm_release=1.1.0)
	openEHR-EHR-OBSERVATION.exclusion.v1.0.0

language
	original_language = <[ISO_639-1::en]>

description
	original_author = <
		["name"] = <"FerroEHR">
	>
	details = <
		["en"] = <
			language = <[ISO_639-1::en]>
			purpose = <"A parent whose protocol a specialisation excludes">
		>
	>
	lifecycle_state = <"unmanaged">

definition
	OBSERVATION[id1] matches {
		data matches {
			HISTORY[id2] matches {
				events matches {
					EVENT[id3] matches {
						data matches {
							ITEM_TREE[id4]
						}
					}
				}
			}
		}
		protocol existence matches {0..1} matches {
			ITEM_TREE[id5] matches {
				items matches {
					ELEMENT[id6] occurrences matches {0..1} matches {
						value matches {
							DV_TEXT[id7]
						}
					}
				}
			}
		}
	}

terminology
	term_definitions = <
		["en"] = <
			["id1"] = <
				text = <"Observation">
				description = <"An observation">
			>
			["id3"] = <
				text = <"Any event">
				description = <"Any event">
			>
			["id6"] = <
				text = <"Method">
				description = <"The method used">
			>
		>
	>
"#;

/// The specialisation, excluding the parent's `protocol` through `attribute`.
fn child(attribute: &str) -> String {
    format!(
        r#"archetype (adl_version=2.4.0; rm_release=1.1.0)
	openEHR-EHR-OBSERVATION.exclusion-no_protocol.v1.0.0

specialize
	openEHR-EHR-OBSERVATION.exclusion.v1

language
	original_language = <[ISO_639-1::en]>

description
	original_author = <
		["name"] = <"FerroEHR">
	>
	details = <
		["en"] = <
			language = <[ISO_639-1::en]>
			purpose = <"Excludes the parent's protocol">
		>
	>
	lifecycle_state = <"unmanaged">

definition
	OBSERVATION[id1.1] matches {{
		{attribute} existence matches {{0}}
	}}

terminology
	term_definitions = <
		["en"] = <
			["id1.1"] = <
				text = <"Observation without protocol">
				description = <"An observation that records no protocol">
			>
		>
	>
"#
    )
}

fn parse(src: &str) -> Archetype {
    parse_artefact(src, Dialect::Adl2).expect("the fixture parses")
}

fn repo() -> ArchetypeRepository {
    let mut repo = ArchetypeRepository::default();
    repo.insert(parse(PARENT));
    repo
}

fn root(a: &Archetype) -> &CComplexObject {
    match a {
        Archetype::AuthoredArchetype(inner) => match inner.as_ref() {
            AuthoredArchetype::AuthoredArchetype(d) => &d.definition,
            AuthoredArchetype::Template(t) => &t.definition,
            AuthoredArchetype::OperationalTemplate(o) => &o.definition,
        },
        Archetype::TemplateOverlay(t) => &t.definition,
    }
}

/// The flat form's `protocol` attribute for the child written with `attribute`.
fn flat_protocol(attribute: &str) -> CAttribute {
    let flat = flat_form(&parse(&child(attribute)), &repo()).expect("the child flattens");
    complex_attributes(root(&flat))
        .iter()
        .find(|a| a.rm_attribute_name == "protocol")
        .cloned()
        .expect("the flat form keeps the excluded attribute")
}

#[test]
fn both_spellings_pass_validation() {
    for attribute in ["/protocol", "protocol"] {
        let errors: Vec<_> = validate_source(
            &child(attribute),
            Some(&repo()),
            &ProductionRmModel,
            &NoTerminologyResolver,
        )
        .expect("the child parses")
        .into_iter()
        .filter(|i| i.severity == Severity::Error)
        .map(|i| i.code)
        .collect();
        assert!(errors.is_empty(), "{attribute}: {errors:?}");
    }
}

#[test]
fn the_flat_form_keeps_the_excluded_attribute_without_children() {
    for attribute in ["/protocol", "protocol"] {
        let protocol = flat_protocol(attribute);
        assert!(
            protocol
                .existence
                .as_ref()
                .is_some_and(MultiplicityInterval::is_prohibited),
            "{attribute}: existence {:?}",
            protocol.existence
        );
        assert!(
            protocol.children.as_deref().unwrap_or_default().is_empty(),
            "{attribute}: the excluded attribute keeps no sub-structure"
        );
    }
}

#[test]
fn the_slash_and_the_bare_name_flatten_alike() {
    assert_eq!(flat_protocol("/protocol"), flat_protocol("protocol"));
}
