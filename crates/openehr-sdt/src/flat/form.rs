// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The fields a data-entry form of a template offers, each named by the FLAT
//! key of its first occurrence (master04 §"Field Identifiers", §"Path
//! Construction", §"Instance Indexing").

use crate::flat::webtemplate::model::{WebTemplate, WebTemplateNode};

/// One field of a form: a node of the template that carries inputs, and the
/// FLAT key a value of its first occurrence is written under.
#[derive(Debug, Clone)]
pub struct FormField<'a> {
    /// The FLAT key, without an attribute suffix (`vitals/body_temperature:0/any_event:0/temperature`).
    pub key: String,
    /// The template node, with its names, inputs, units, ranges and coded lists.
    pub node: &'a WebTemplateNode,
}

/// The fields a form of `wt` offers, in template order.
///
/// A field is a node that carries inputs, except one the composition context
/// fills (`inContext`, master04 §"Web Template Metadata"), which a FLAT
/// document writes under `ctx/` instead.
#[must_use]
pub fn form_fields(wt: &WebTemplate) -> Vec<FormField<'_>> {
    let mut fields = Vec::new();
    collect(&wt.tree, wt.tree.id.clone(), &mut fields);
    fields
}

/// Adds the fields under `node`, whose FLAT key is `key`, to `fields`.
fn collect<'a>(node: &'a WebTemplateNode, key: String, fields: &mut Vec<FormField<'a>>) {
    if node.in_context == Some(true) {
        return;
    }
    if !node.inputs.is_empty() {
        fields.push(FormField { key, node });
        return;
    }
    for child in &node.children {
        collect(child, format!("{key}/{}", child.flat_segment()), fields);
    }
}
