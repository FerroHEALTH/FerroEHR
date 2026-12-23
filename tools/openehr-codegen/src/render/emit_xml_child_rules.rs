// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The children the read loop of a generated reader treats by the schema
//! alone: refused by name, held to a fixed value, or refused when empty.

use std::collections::{BTreeMap, BTreeSet};

use crate::load::xsd::XsdModel;
use crate::plan::XmlField;
use crate::plan::xml_overrides::xml_schema_spelling;
use crate::render::emit_xml::xsd_shape;

/// What the read loop does with the children the fields alone do not settle.
pub(super) struct ChildRules {
    /// Declared elements no field reads, which are refused by name
    /// unless the RM computes them.
    pub(super) unmodeled: Vec<String>,
    /// Boolean elements with a `fixed` value, checked and not kept.
    pub(super) fixed: BTreeMap<String, bool>,
    /// Text elements whose simple type refuses the empty string.
    pub(super) nonempty: BTreeSet<String>,
}

/// The elements of `spec` with a `fixed` value constraint.
///
/// # Panics
/// When a fixed element is not an `xs:boolean`, the one type a closure fixes.
pub(super) fn xsd_fixed_elements(spec: &str, xsd: &XsdModel) -> BTreeMap<String, bool> {
    let Some(shape) = xsd_shape(spec, xsd) else {
        return BTreeMap::new();
    };
    xsd.flattened(shape)
        .1
        .into_iter()
        .filter_map(|e| e.fixed.clone().map(|fixed| (e, fixed)))
        .map(|(e, fixed)| {
            let value = match (e.type_name.as_str(), fixed.as_str()) {
                ("xs:boolean", "false" | "0") => false,
                ("xs:boolean", "true" | "1") => true,
                _ => panic!("{spec}.{}: fixed {fixed:?} on a {}", e.name, e.type_name),
            };
            (e.name, value)
        })
        .collect()
}

/// The elements of `spec` whose simple type has an `xs:minLength` above zero.
pub(super) fn xsd_nonempty_elements(spec: &str, xsd: &XsdModel) -> BTreeSet<String> {
    let Some(shape) = xsd_shape(spec, xsd) else {
        return BTreeSet::new();
    };
    xsd.flattened(shape)
        .1
        .into_iter()
        .filter(|e| {
            xsd.simple_types
                .get(&e.type_name)
                .is_some_and(|t| t.refuses_empty)
        })
        .map(|e| e.name)
        .collect()
}

/// The elements the XSD declares for `spec` that no field reads, which the
/// reader refuses by name unless the RM computes them.
pub(super) fn xsd_unmodeled_elements(
    spec: &str,
    fields: &[XmlField],
    xsd: &XsdModel,
) -> Vec<String> {
    let Some(shape) = xsd_shape(spec, xsd) else {
        return Vec::new();
    };
    let modeled: BTreeSet<&str> = fields
        .iter()
        .flat_map(|f| {
            let wire = f.wire_name.as_str();
            [Some(wire), xml_schema_spelling(spec, wire)]
        })
        .flatten()
        .collect();
    let (_, elems) = xsd.flattened(shape);
    elems
        .into_iter()
        .filter(|e| e.fixed.is_none())
        .map(|e| e.name)
        .filter(|name| !modeled.contains(name.as_str()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}
