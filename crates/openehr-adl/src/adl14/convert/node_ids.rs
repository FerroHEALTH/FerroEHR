// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Node-id renumbering: every 1.4 node code mapped to its ADL2 code, an id-less
//! node given a minted one, and a container child's minted code defined in the
//! terminology.

use std::collections::BTreeMap;

use openehr_am::v2_4::aom2::constraint_model::c_complex_object::CComplexObject;
use openehr_am::v2_4::aom2::constraint_model::c_object::CObject;
use openehr_am::v2_4::aom2::definitions::adl_code_definitions::AdlCodeDefinitionsData;
use openehr_am::v2_4::aom2::terminology::archetype_term::ArchetypeTerm;

use super::Converter;
use crate::adl14::code_shift::recode;
use crate::adl14::walk::cco_data_mut;
use crate::aom::access::{common_mut, tuple_primitive_node_ids_mut};

impl Converter<'_> {
    pub(super) fn renumber_nodes(&mut self, def: &mut CComplexObject) {
        renumber_cco(def, self, None);
        if let CComplexObject::CComplexObject(d) = def {
            self.root_id = d.node_id.clone();
        }
    }

    fn new_node_id(&mut self, old: &str, site: Option<MintSite<'_>>) -> String {
        if old.is_empty() {
            let fresh = self.alloc_id();
            self.assigned_node_ids.insert(fresh.clone());
            if let Some(site) = site {
                self.container_mints.push(ContainerMint {
                    code: fresh.clone(),
                    parent: site.parent.to_owned(),
                    parent_type: site.parent_type.to_owned(),
                    attribute: site.attribute.to_owned(),
                    rm_type: site.rm_type.to_owned(),
                });
            }
            return fresh;
        }
        let mapped = self
            .node_map
            .get(old)
            .cloned()
            .unwrap_or_else(|| recode(self.cfg.coding, old, "id"));
        if self.assigned_node_ids.insert(mapped.clone()) {
            return mapped;
        }
        // A second occurrence of a reused 1.4 code: 1.4 node ids are only
        // sibling-unique, ADL2 requires archetype-wide uniqueness (VCOSU,
        // `AOM2/master04.5` §Validity Rules: C_OBJECT) — mint a fresh id and
        // clone the first id's terminology in the rebuild.
        let fresh = self.alloc_id();
        self.assigned_node_ids.insert(fresh.clone());
        self.minter.log.note(format!(
            "reused 1.4 node code {old} re-minted as {fresh} (archetype-wide id uniqueness)"
        ));
        self.dup_mints.push((mapped, fresh.clone()));
        fresh
    }

    /// Defines each container child's minted code in one language's `out`, from
    /// the parent's text there or, failing that, the parent's RM type.
    pub(super) fn define_container_mints(&self, out: &mut BTreeMap<String, ArchetypeTerm>) {
        for mint in &self.container_mints {
            let parent = out
                .get(&mint.parent)
                .map_or(mint.parent_type.as_str(), |t| t.text.as_str());
            let text = format!("{parent}: {}", mint.attribute);
            let description = format!("{text} ({})", mint.rm_type);
            let term = ArchetypeTerm {
                code: mint.code.clone(),
                text,
                description,
                other_items: None,
            };
            out.insert(mint.code.clone(), term);
        }
    }

    /// Names each container child's minted code in the conversion record.
    pub(super) fn note_container_mints(&mut self) {
        for mint in &self.container_mints {
            self.minter.log.note(format!(
                "id-less node {}/{} minted as {} with a term from its parent (VATID)",
                mint.parent, mint.attribute, mint.code
            ));
        }
    }
}

/// Where an id-less 1.4 node sits under a multiply-valued attribute.
#[derive(Debug, Clone, Copy)]
struct MintSite<'s> {
    parent: &'s str,
    parent_type: &'s str,
    attribute: &'s str,
    rm_type: &'s str,
}

/// A code minted for an id-less container child, and the text its term takes.
#[derive(Debug)]
pub(super) struct ContainerMint {
    code: String,
    parent: String,
    parent_type: String,
    attribute: String,
    rm_type: String,
}

fn renumber_cco(cco: &mut CComplexObject, cx: &mut Converter<'_>, site: Option<MintSite<'_>>) {
    let Some(d) = cco_data_mut(cco) else { return };
    d.node_id = cx.new_node_id(&d.node_id, site);
    let coding = cx.cfg.coding;
    tuple_primitive_node_ids_mut(d).for_each(|id| coding.recode_primitive_node_id(id));
    let parent = d.node_id.clone();
    let parent_type = d.rm_type_name.clone();
    for attr in d.attributes.iter_mut().flatten() {
        // NOTE: AOM2 master07 §Overview makes a term optional only on a child of
        // a single-valued attribute, so a container child's minted code needs one.
        let is_multiple = attr.is_multiple;
        for child in attr.children.iter_mut().flatten() {
            let rm_type = common_mut(child).0.clone();
            let child_site = is_multiple.then_some(MintSite {
                parent: &parent,
                parent_type: &parent_type,
                attribute: &attr.rm_attribute_name,
                rm_type: &rm_type,
            });
            renumber_obj(child, cx, child_site);
        }
    }
    for tuple in d.attribute_tuples.iter_mut().flatten() {
        for member in tuple.members.iter_mut().flatten() {
            for child in member.children.iter_mut().flatten() {
                renumber_obj(child, cx, None);
            }
        }
    }
}

fn renumber_obj(obj: &mut CObject, cx: &mut Converter<'_>, site: Option<MintSite<'_>>) {
    match obj {
        CObject::CComplexObject(cco) => renumber_cco(cco, cx, site),
        CObject::CComplexObjectProxy(p) => {
            p.node_id = cx.new_node_id(&p.node_id, site);
            p.target_path = rewrite_path(&p.target_path, cx);
        }
        CObject::ArchetypeSlot(s) => {
            s.node_id = cx.new_node_id(&s.node_id, site);
            let assertions = s.includes.iter_mut().chain(s.excludes.iter_mut()).flatten();
            assertions.for_each(|a| crate::rules::recode_slot_matcher(a, cx.cfg.coding));
        }
        primitive => cx
            .cfg
            .coding
            .recode_primitive_node_id(common_mut(primitive).1),
    }
}

fn rewrite_path(path: &str, cx: &Converter<'_>) -> String {
    // Rewrite `[atNNNN]` predicates in an ADL path to their converted codes.
    let mut out = String::with_capacity(path.len());
    let mut chars = path.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '[' {
            // Read to the matching ']'.
            let start = i + 1;
            let rest = path.get(start..).unwrap_or_default();
            if let Some(end) = rest.find(']')
                && let Some(code) = rest.get(..end)
            {
                out.push('[');
                out.push_str(&converted_predicate_code(code, cx));
                out.push(']');
                for _ in 0..=end {
                    chars.next();
                }
                continue;
            }
        }
        out.push(c);
    }
    out
}

/// The converted spelling of one path-predicate code.
fn converted_predicate_code(code: &str, cx: &Converter<'_>) -> String {
    if let Some(id) = cx.node_map.get(code) {
        return id.clone();
    }
    if AdlCodeDefinitionsData::is_at_code(code) {
        return recode(cx.cfg.coding, code, "id");
    }
    code.to_owned()
}
