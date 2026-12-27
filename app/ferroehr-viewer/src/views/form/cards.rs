// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The cards of a form: one for each entry, under the sections around it.
//!
//! RM 1.2.0 `ehr`, `SECTION` and `ENTRY`: a section is a heading its author
//! files entries under, and an entry the smallest unit that states something
//! of its own. No specification governs how a form is grouped: our own design.

use openehr_sdt::flat::form::{FormField, form_fields};
use openehr_sdt::flat::webtemplate::model::{WebTemplate, WebTemplateNode};
use serde::Serialize;

use crate::views::form::kinds::below;
use crate::views::form::{Field, label};

/// A section around an entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Section {
    /// The FLAT key of its first occurrence.
    pub key: String,
    /// Its name in the template's language.
    pub name: String,
    /// Whether the template asks for it.
    pub required: bool,
}

/// Whether a group has no stored value beside those it shows.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde calls `skip_serializing_if` with a reference"
)]
fn is_none_more(more: &usize) -> bool {
    *more == 0
}

/// The fields of one entry, or of another item of the composition that is no
/// section, such as its context.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Group {
    /// The FLAT key of its first occurrence.
    pub key: String,
    /// The sections around it, the outermost first.
    pub sections: Vec<Section>,
    /// The item's name in the template's language.
    pub name: String,
    /// The archetype it is an instance of, without the `openEHR-EHR-`
    /// prefix, when it is an archetype root.
    pub archetype: Option<String>,
    /// Whether the template asks for it in the sections around it.
    pub required: bool,
    /// Its fields, in the template's order.
    pub fields: Vec<Field>,
    /// How many stored values of the item the form does not show, such as
    /// those of a second event.
    #[serde(skip_serializing_if = "is_none_more")]
    pub more: usize,
}

/// Whether the template asks for `node` where it stands.
fn is_asked(node: &WebTemplateNode) -> bool {
    node.min.is_some_and(|min| min >= 1)
}

impl Group {
    /// The groups of a form of `wt` that have a field, in the template's order.
    pub(super) fn all(wt: &WebTemplate) -> Vec<Self> {
        let mut groups = Vec::new();
        let root = &wt.tree;
        // NOTE: master04 §"Web Template Metadata": the COMPOSITION's category, language,
        // territory and composer are in context, which the form writes from its context block.
        let items = root.children.iter().filter(|item| {
            !matches!(
                item.aql_path.as_str(),
                "/category" | "/language" | "/territory" | "/composer"
            )
        });
        let fields = form_fields(wt);
        for item in items {
            gather(item, &root.id, &[], &fields, &mut groups);
        }
        groups
    }
}

/// Adds the group of `node`, which stands below the key `above` in `sections`,
/// to `groups`, or those of what stands in it when it is a section.
fn gather(
    node: &WebTemplateNode,
    above: &str,
    sections: &[Section],
    fields: &[FormField<'_>],
    groups: &mut Vec<Group>,
) {
    let key = format!("{above}/{}", node.flat_segment());
    if node.rm_type == "SECTION" {
        let mut within = sections.to_vec();
        within.push(Section {
            key: key.clone(),
            name: label(node),
            required: is_asked(node),
        });
        for item in &node.children {
            gather(item, &key, &within, fields, groups);
        }
        return;
    }
    let under: Vec<Field> = fields
        .iter()
        .filter(|field| below(&field.key, &key).is_some())
        .map(Field::of)
        .collect();
    if under.is_empty() {
        return;
    }
    groups.push(Group {
        key,
        sections: sections.to_vec(),
        name: label(node),
        archetype: node
            .node_id
            .as_deref()
            .filter(|id| id.starts_with("openEHR-"))
            .map(|id| id.strip_prefix("openEHR-EHR-").unwrap_or(id).to_owned()),
        required: is_asked(node),
        fields: under,
        more: 0,
    });
}
