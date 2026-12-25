// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An operational template is valid with and without a `specialize` clause.
//!
//! OPT2 `master03-opt_raw.adoc` §Artefact Structure gives it none, and its root
//! code still carries the specialisation of the template it came from. AOM2
//! `OPERATIONAL_TEMPLATE` asks `is_specialised`, and the example of ITS-REST
//! 1.1.0 `definition_template_adl2_upload` names the parent. VACSD (AOM2
//! `master03-archetype_package.adoc`) holds for every other artefact, and for
//! an operational template that names a parent.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test fixture plumbing outside #[test] fns, which the clippy.toml allow-*-in-tests scoping does not reach"
)]

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::create_opt;
use openehr_adl::parse::Dialect;
use openehr_adl::print::print;
use openehr_adl::validate::bindings::NoTerminologyResolver;
use openehr_adl::validate::catalogue::{Severity, ValidationCode};
use openehr_adl::validate::rm::ProductionRmModel;
use openehr_adl::validate::validate_source;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;

/// The COMPOSITION archetype the template specialises.
const PARENT: &str = include_str!("../../../../corpus/fixtures/adl2/archetype/cnf_encounter.adls");
/// The OBSERVATION archetype that fills its slot.
const FILLER: &str = include_str!("../../../../corpus/fixtures/adl2/archetype/cnf_count_a.adls");
/// The template: its root is `id1.1` and it adds `id2.1`.
const TEMPLATE: &str = include_str!("../../../../corpus/fixtures/adl2/opt/flat_parity_a.adls");

fn parse(src: &str) -> Archetype {
    parse_artefact(src, Dialect::Adl2).expect("the fixture must parse")
}

fn holding(sources: &[&str]) -> ArchetypeRepository {
    let mut repo = ArchetypeRepository::default();
    for source in sources {
        repo.insert(parse(source));
    }
    repo
}

/// The operational template of [`TEMPLATE`] over `filler`, as the crate
/// prints it.
fn printed(filler: &str) -> String {
    let opt = create_opt(&parse(TEMPLATE), &holding(&[PARENT, filler]))
        .expect("the operational template")
        .template;
    print(&Archetype::AuthoredArchetype(Box::new(
        AuthoredArchetype::OperationalTemplate(Box::new(opt)),
    )))
    .expect("it prints")
}

/// `src` with `from` replaced by `to`; `from` must occur.
fn edit(src: &str, from: &str, to: &str) -> String {
    assert!(src.contains(from), "{from:?} must occur in:\n{src}");
    src.replace(from, to)
}

/// `opt` naming `parent`, as the example of ITS-REST does.
fn naming(opt: &str, parent: &str) -> String {
    let clause = format!("\nspecialize\n    {parent}\n\nlanguage\n");
    edit(opt, "\nlanguage\n", &clause)
}

/// The errors of `src` over the archetypes of `stored`.
fn errors(src: &str, stored: &[&str]) -> Vec<(ValidationCode, String)> {
    validate_source(
        src,
        Some(&holding(stored)),
        &ProductionRmModel,
        &NoTerminologyResolver,
    )
    .unwrap_or_else(|e| panic!("the text must parse: {e:?}\n{src}"))
    .into_iter()
    .filter(|issue| issue.severity == Severity::Error)
    .map(|issue| (issue.code, issue.message))
    .collect()
}

fn codes(src: &str, stored: &[&str]) -> Vec<ValidationCode> {
    errors(src, stored)
        .into_iter()
        .map(|(code, _)| code)
        .collect()
}

#[test]
fn both_published_forms_are_valid_with_and_without_the_sources() {
    let opt = printed(FILLER);
    assert!(
        !opt.lines().any(|line| line.trim() == "specialize"),
        "OPT2's form states no parent:\n{opt}"
    );
    assert!(
        opt.contains("COMPOSITION[id1.1]"),
        "the root code keeps the specialisation:\n{opt}"
    );
    let named = naming(&opt, "openEHR-EHR-COMPOSITION.cnf_encounter.v1");
    for (form, src) in [("OPT2", &opt), ("ITS-REST", &named)] {
        for stored in [&[][..], &[PARENT, FILLER][..]] {
            assert_eq!(errors(src, stored), Vec::new(), "{form}:\n{src}");
        }
    }
}

/// OPT2 §Flattening replaces a `use_node` by "an inline copy of the target
/// structure", so the ids below the target stand twice in the text.
#[test]
fn an_inlined_reference_repeats_the_ids_of_its_target() {
    let filler = edit(
        &edit(
            FILLER,
            "OBSERVATION[id1] matches {    -- Observation one\n",
            "OBSERVATION[id1] matches {    -- Observation one\n        \
             protocol matches {\n            \
             use_node ITEM_TREE[id7] /data[id2]/events[id3]/data[id4]\n        }\n",
        ),
        "            [\"id6\"] =",
        "            [\"id7\"] = <text = <\"Copy\">; description = <\"The same tree\">>\n            [\"id6\"] =",
    );
    let opt = printed(&filler);
    assert_eq!(opt.matches("ELEMENT[id5]").count(), 2, "two copies:\n{opt}");
    assert_eq!(errors(&opt, &[]), Vec::new(), "{opt}");

    let another = opt.replacen("ELEMENT[id5]", "CLUSTER[id5]", 1);
    assert!(
        codes(&another, &[]).contains(&ValidationCode::Vcosu),
        "an id of two types is no copy"
    );
}

#[test]
fn a_specialised_root_without_a_parent_is_refused_for_an_archetype_and_a_template() {
    let unnamed = edit(
        TEMPLATE,
        "specialize\n    openEHR-EHR-COMPOSITION.cnf_encounter.v1\n\n",
        "",
    );
    let archetype = unnamed.replacen("template (", "archetype (", 1);
    for src in [&unnamed, &archetype] {
        assert!(
            codes(src, &[PARENT, FILLER]).contains(&ValidationCode::Vacsd),
            "{src}"
        );
    }
}

#[test]
fn a_stated_parent_that_cannot_be_the_templates_is_refused() {
    let opt = printed(FILLER);

    let class = naming(&opt, "openEHR-EHR-OBSERVATION.cnf_count_a.v1");
    for stored in [&[][..], &[PARENT, FILLER][..]] {
        assert_eq!(
            codes(&class, stored),
            [ValidationCode::Vsonct],
            "a COMPOSITION specialises no OBSERVATION, stored or not"
        );
    }

    // A stored parent at the template's own depth: the template would be one
    // level below it.
    let sibling = edit(
        TEMPLATE,
        "COMPOSITION.cnf_adl2_flat_a.",
        "COMPOSITION.cnf_adl2_flat_z.",
    );
    let level = naming(&opt, "openEHR-EHR-COMPOSITION.cnf_adl2_flat_z.v1");
    assert_eq!(
        codes(&level, &[PARENT, FILLER, &sibling]),
        [ValidationCode::Vacsd]
    );
}

#[test]
fn a_level_the_node_ids_do_not_have_is_refused_in_both_forms() {
    // The root says "not specialised", and `id2.1` below it says it is.
    let flat_root = edit(&printed(FILLER), "COMPOSITION[id1.1]", "COMPOSITION[id1]");
    assert!(
        codes(&flat_root, &[]).contains(&ValidationCode::Vtsd),
        "a code deeper than the template's own level"
    );
    let named = naming(&flat_root, "openEHR-EHR-COMPOSITION.cnf_encounter.v1");
    assert!(
        codes(&named, &[]).contains(&ValidationCode::Vacsd),
        "a parent named by a text whose root is not specialised"
    );
}
