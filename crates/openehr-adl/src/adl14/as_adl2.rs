// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The ADL 1.4 meaning of absent `occurrences` and of a slot's lone list, stated
//! once an artefact enters the ADL 2 model unconverted.
//!
//! The two languages read the same silence differently. ADL 1.4 takes an absent
//! `occurrences` as `{1..1}` (`ADL1.4/master05-cadl.adoc` §Occurrences), ADL 2 as
//! `0..cardinality.upper` (`AOM2/master04.5` §Occurrences inferencing rules), and
//! a slot's lone list binds in 1.4 alone ([`super::slots`]). No specification
//! governs an unconverted 1.4 artefact in an ADL 2 template: our own design.
//!
//! NOTE: FerroEHR #2923, confirmed upstream, ADL 1.4 `master05-cadl.adoc` §Existence: the
//! `{1..1}` of an absent `existence` contradicts the reference model's `ELEMENT`, so it is left
//! unstated, here and in the conversion, and read as in ADL 2 (`master04.3` §Existence).

use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;

use super::multiplicity::materialise_adl14_occurrences;
use super::slots::bind_lone_lists;

/// States the ADL 1.4 occurrences and slot lists of `archetype` in ADL 2's form.
pub(crate) fn state_defaults(archetype: &mut Archetype) {
    let Archetype::AuthoredArchetype(authored) = archetype else {
        return;
    };
    let definition = match authored.as_mut() {
        AuthoredArchetype::AuthoredArchetype(a) => &mut a.definition,
        AuthoredArchetype::Template(t) => &mut t.definition,
        AuthoredArchetype::OperationalTemplate(o) => &mut o.definition,
    };
    bind_lone_lists(definition);
    materialise_adl14_occurrences(definition);
}
