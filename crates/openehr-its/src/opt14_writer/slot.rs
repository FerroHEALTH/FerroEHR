// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Whether an archetype slot admits a filler, and whether a template may
//! close it.
//!
//! A 1.4 slot constrains its fillers with `include` and `exclude` assertions
//! on `archetype_id/value` (`AM/docs/ADL1.4/master05-cadl.adoc` §Archetype
//! Slots: "every constraint inside the block starting on an `allow_archetype`
//! line contains constraints that must be met by archetypes in order to fill
//! the slot"). This module reads each assertion against the filler and
//! decides by [`crate::adl14_slot::admits`], the one 1.4 rule the composition
//! validator applies too.

use regex::Regex;

use super::{interval, path};
use crate::adl14_slot::{self, AssertionMatch};
use crate::opt14::types::{ArchetypeSlot, Assertion, CObject, ExprItem, OperatorKind};
use crate::xml::runtime::XmlAny;

/// What one assertion matches: a regular expression or a list of ids.
#[derive(Debug)]
enum Matcher {
    /// `archetype_id/value matches {/pattern/}`.
    Pattern { source: String, regex: Regex },
    /// `archetype_id/value matches {"id", …}`.
    List(Vec<String>),
}

impl Matcher {
    /// Returns whether the matcher admits every archetype id.
    fn is_open(&self) -> bool {
        match self {
            Self::Pattern { source, .. } => adl14_slot::open_pattern(source),
            Self::List(_) => false,
        }
    }

    /// How the matcher reads against `archetype_id`.
    fn read(&self, archetype_id: &str) -> AssertionMatch {
        AssertionMatch {
            open: self.is_open(),
            matched: Some(self.matches(archetype_id)),
        }
    }

    fn matches(&self, archetype_id: &str) -> bool {
        match self {
            Self::Pattern { regex, .. } => regex.is_match(archetype_id),
            Self::List(ids) => ids.iter().any(|id| id == archetype_id),
        }
    }
}

/// Why a slot cannot be evaluated.
#[derive(Debug)]
pub(super) enum SlotError {
    /// An assertion has a form other than an archetype-id match.
    Unsupported,
    /// An assertion's pattern does not compile.
    Pattern {
        /// The pattern as written.
        pattern: String,
        /// The compiler's error.
        source: regex::Error,
    },
}

/// Reads the `archetype_id/value matches {…}` constraint of one assertion.
fn matcher(assertion: &Assertion) -> Result<Matcher, SlotError> {
    let ExprItem::ExprBinaryOperator(op) = assertion.expression.as_ref() else {
        return Err(SlotError::Unsupported);
    };
    let (ExprItem::ExprLeaf(left), ExprItem::ExprLeaf(right)) =
        (op.left_operand.as_ref(), op.right_operand.as_ref())
    else {
        return Err(SlotError::Unsupported);
    };
    if op.operator != OperatorKind::Matches || left.item.text().trim() != "archetype_id/value" {
        return Err(SlotError::Unsupported);
    }
    c_string(&right.item)
}

/// Reads the `C_STRING` constraint leaf on the right of the match.
fn c_string(item: &XmlAny) -> Result<Matcher, SlotError> {
    if item.xsi_type() != Some("C_STRING") {
        return Err(SlotError::Unsupported);
    }
    if let Some(pattern) = item.child("pattern") {
        let source = pattern.text();
        // NOTE: ADL2 master04.5-cadl_primitive_types.adoc §Regular Expression: `...` "matches
        // any 3 characters" and `ab?` "the strings "a" and "ab"", so a pattern matches the whole id.
        let regex =
            Regex::new(&format!("^(?:{source})$")).map_err(|source_error| SlotError::Pattern {
                pattern: source.clone(),
                source: source_error,
            })?;
        return Ok(Matcher::Pattern { source, regex });
    }
    let ids: Vec<String> = item.children_named("list").map(XmlAny::text).collect();
    if ids.is_empty() {
        return Err(SlotError::Unsupported);
    }
    Ok(Matcher::List(ids))
}

/// Returns whether `slot` admits the archetype `archetype_id`.
pub(super) fn admits(slot: &ArchetypeSlot, archetype_id: &str) -> Result<bool, SlotError> {
    let read = |assertions: &[Assertion]| {
        assertions
            .iter()
            .map(|assertion| matcher(assertion).map(|m| m.read(archetype_id)))
            .collect::<Result<Vec<_>, _>>()
    };
    Ok(adl14_slot::admits(
        &read(&slot.includes)?,
        &read(&slot.excludes)?,
    ))
}

/// Returns whether removing the node at `index` of `siblings` keeps its
/// occurrences lower bound: an optional node, or a slot whose `fillers`
/// (none when absent), placed right after it, carry that bound together.
///
/// ADL 2 `master09.05-spec_object_redef.adoc` §Slot Filling and Redefinition:
/// a template may redefine a slot "to close it to filling", and "If fillers
/// are specified, closing the slot as well is typical".
pub(super) fn closes_within(siblings: &[CObject], index: usize, fillers: Option<&usize>) -> bool {
    let Some(node) = siblings.get(index) else {
        return true;
    };
    let lower = interval::inclusive_bounds(path::occurrences(node))
        .0
        .unwrap_or(0);
    if lower < 1 {
        return true;
    }
    if !matches!(node, CObject::ArchetypeSlot(_)) {
        return false;
    }
    let carried = siblings
        .iter()
        .skip(index.saturating_add(1))
        .take(fillers.copied().unwrap_or(0))
        .filter_map(|filler| interval::inclusive_bounds(path::occurrences(filler)).0)
        .fold(0_i64, i64::saturating_add);
    carried >= lower
}

#[cfg(test)]
mod tests {
    use super::admits;
    use crate::opt14::types::ArchetypeSlot;

    fn slot(includes: &[&str], excludes: &[&str]) -> ArchetypeSlot {
        let xml = format!(
            "<children xmlns=\"http://schemas.openehr.org/v1\" \
             xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:type=\"ARCHETYPE_SLOT\">\
             <rm_type_name>CLUSTER</rm_type_name><occurrences><lower_included>true</lower_included>\
             <lower_unbounded>false</lower_unbounded><upper_unbounded>true</upper_unbounded>\
             <lower>0</lower></occurrences><node_id>at0001</node_id>{}{}</children>",
            includes
                .iter()
                .map(|p| assertion("includes", p))
                .collect::<String>(),
            excludes
                .iter()
                .map(|p| assertion("excludes", p))
                .collect::<String>()
        );
        crate::xml::runtime::from_xml(&xml).expect("a well-formed slot")
    }

    fn assertion(tag: &str, pattern: &str) -> String {
        format!(
            "<{tag}><expression xsi:type=\"EXPR_BINARY_OPERATOR\"><type>Boolean</type>\
             <operator>2007</operator><precedence_overridden>false</precedence_overridden>\
             <left_operand xsi:type=\"EXPR_LEAF\"><type>String</type>\
             <item xsi:type=\"xsd:string\">archetype_id/value</item>\
             <reference_type>attribute</reference_type></left_operand>\
             <right_operand xsi:type=\"EXPR_LEAF\"><type>C_STRING</type>\
             <item xsi:type=\"C_STRING\"><pattern>{pattern}</pattern></item>\
             <reference_type>constraint</reference_type></right_operand></expression></{tag}>"
        )
    }

    const DEVICE: &str = "openEHR-EHR-CLUSTER.device.v1";
    const ADDRESS: &str = "openEHR-EHR-CLUSTER.address.v1";

    #[test]
    fn a_lone_list_binds() {
        let only_device = slot(&["openEHR-EHR-CLUSTER\\.device\\.v1"], &[]);
        assert!(admits(&only_device, DEVICE).expect("evaluable"));
        assert!(!admits(&only_device, ADDRESS).expect("evaluable"));
        let no_device = slot(&[], &["openEHR-EHR-CLUSTER\\.device\\.v1"]);
        assert!(!admits(&no_device, DEVICE).expect("evaluable"));
        assert!(admits(&no_device, ADDRESS).expect("evaluable"));
    }

    #[test]
    fn a_substantive_include_with_an_open_exclude_binds() {
        let binding = slot(
            &["openEHR-EHR-CLUSTER\\.device(-[a-zA-Z0-9_]+)*\\.v1"],
            &[".*"],
        );
        assert!(admits(&binding, DEVICE).expect("evaluable"));
        assert!(admits(&binding, "openEHR-EHR-CLUSTER.device-pump.v1").expect("evaluable"));
        assert!(!admits(&binding, ADDRESS).expect("evaluable"));
    }

    #[test]
    fn a_substantive_exclude_with_an_open_include_binds() {
        let binding = slot(&[".*"], &["openEHR-EHR-CLUSTER\\.address\\.v1"]);
        assert!(admits(&binding, DEVICE).expect("evaluable"));
        assert!(!admits(&binding, ADDRESS).expect("evaluable"));
    }

    #[test]
    fn a_pattern_matches_the_whole_id() {
        let binding = slot(&["openEHR-EHR-CLUSTER\\.device\\.v1"], &[".*"]);
        assert!(!admits(&binding, "openEHR-EHR-CLUSTER.device.v12").expect("evaluable"));
        assert!(!admits(&binding, "x-openEHR-EHR-CLUSTER.device.v1").expect("evaluable"));
    }

    #[test]
    fn an_invalid_pattern_is_refused() {
        let broken = slot(&["openEHR-EHR-CLUSTER\\.device(\\.v1"], &[".*"]);
        assert!(admits(&broken, DEVICE).is_err());
    }
}
