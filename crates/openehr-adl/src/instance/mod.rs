// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The check of a canonical-JSON instance against an operational template.
//!
//! The AOM2 `valid_value` cascade (`AOM2/master04.2-constraint_model-semantics.adoc`
//! §`Valid_value`), run over any class model a [`RmModel`] describes: the openEHR
//! RM, or the RM extended by a non-RM class table through
//! [`ExtendedRmModel`](crate::validate::rm_extended::ExtendedRmModel), such as
//! the PROC 2.0.0 draft. It reports type conformance (§`Rm_type_name` and
//! Reference Model Type Matching), node ids (`ADL2/master04.3` §Node
//! Identifiers), attribute existence and cardinality (§Attribute Nodes),
//! occurrences (`AOM2/master04.5` §Occurrences inferencing rules), archetype
//! roots and slots (`ADL2/master04.3` §Archetype Slots), and the primitive
//! constraints (`AOM2/master04.2` §Primitive Types, `ADL2/master04.5`).

#![expect(
    clippy::disallowed_types,
    reason = "the instance is openEHR canonical JSON by definition (ITS-JSON), walked against a \
              class table for any class model, so serde_json::Value IS the subject matter (#1694)"
)]

mod primitive;
mod temporal;

use std::fmt;

use openehr_am::v2_4::aom2::archetype::operational_template::OperationalTemplate;
use openehr_am::v2_4::aom2::constraint_model::archetype_slot::ArchetypeSlot;
use openehr_am::v2_4::aom2::constraint_model::c_attribute::CAttribute;
use openehr_am::v2_4::aom2::constraint_model::c_complex_object::CComplexObject;
use openehr_am::v2_4::aom2::constraint_model::c_object::CObject;
use openehr_am::v2_4::aom2::terminology::archetype_terminology::ArchetypeTerminology;
use serde_json::{Map, Value};

use crate::aom::access::{
    AomType, aom_type, complex_attributes, complex_node_id, complex_rm_type, object_node_id,
    object_rm_type,
};
use crate::aom::interval::{Bounds, bounds, display_bounds};
use crate::hrid::{raw_id_lookup_key, raw_id_version};
use crate::opt::RawOpt;
use crate::paths::{child_path, locate};
use crate::validate::conformance::effective_occurrences;
use crate::validate::rm::RmModel;
use crate::validate::slots::slot_admits;

/// The kind of constraint an instance violates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum FindingKind {
    /// The dynamic type, or the JSON kind of a primitive value, does not
    /// conform to the node's `rm_type_name` (`AOM2/master04.2` §`Rm_type_name`).
    Type,
    /// The `archetype_node_id` matches no sibling object node
    /// (`ADL2/master04.3` §Node Identifiers).
    NodeId,
    /// The `archetype_node_id` is not the archetype a `C_ARCHETYPE_ROOT` names.
    ArchetypeRoot,
    /// The archetype is not admitted by an `ARCHETYPE_SLOT`
    /// (`ADL2/master04.3` §Formal Semantics of include and exclude Constraints).
    Slot,
    /// An attribute is absent against its existence, or present against
    /// `existence matches {0}` (`ADL2/master04.3` §Existence).
    Existence,
    /// A container's member count is outside its cardinality
    /// (`ADL2/master04.3` §Cardinality).
    Cardinality,
    /// The members matching one object node are outside its effective
    /// occurrences (`ADL2/master04.3` §Occurrences).
    Occurrences,
    /// A primitive value fails its `C_PRIMITIVE_OBJECT` constraint
    /// (`ADL2/master04.5`).
    Primitive,
}

/// One constraint violation of an instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceFinding {
    /// The kind of constraint violated.
    pub kind: FindingKind,
    /// The RFC 6901 JSON Pointer of the offending value in the instance.
    pub instance_path: String,
    /// The ADL path of the violated node in the operational template, empty
    /// for the root object.
    pub constraint_path: String,
    /// A human-readable statement of the violation.
    pub message: String,
}

/// A check of canonical-JSON instances against one operational template over
/// one class model.
///
/// Findings come back in instance walk order: attributes in the order the
/// template constrains them, container members in array order.
pub struct InstanceChecker<'a> {
    opt: &'a OperationalTemplate,
    model: &'a dyn RmModel,
    prohibited: &'a [String],
}

impl fmt::Debug for InstanceChecker<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstanceChecker")
            .field("template", &self.opt.archetype_id.to_string())
            .field("model", &self.model.name())
            .field("prohibited", &self.prohibited)
            .finish()
    }
}

impl<'a> InstanceChecker<'a> {
    /// Creates a checker over an operational template and the class model its
    /// instances are made of.
    #[must_use]
    pub fn new(opt: &'a OperationalTemplate, model: &'a dyn RmModel) -> Self {
        Self {
            opt,
            model,
            prohibited: &[],
        }
    }

    /// Creates a checker over a raw template, which also refuses each attribute
    /// the template removed for `existence matches {0}`.
    #[must_use]
    pub fn from_raw(raw: &'a RawOpt, model: &'a dyn RmModel) -> Self {
        Self {
            opt: &raw.template,
            model,
            prohibited: &raw.prohibited_attributes,
        }
    }

    /// Returns every violation of the template by `instance`, empty when it
    /// conforms.
    #[must_use]
    pub fn check(&self, instance: &Value) -> Vec<InstanceFinding> {
        let mut walk = Walk {
            checker: self,
            terminology: &self.opt.terminology,
            out: Vec::new(),
        };
        let root = &self.opt.definition;
        let rm_type = complex_rm_type(root);
        if !walk.type_admits(instance, rm_type) {
            walk.push(
                FindingKind::Type,
                "",
                "",
                format!("{} does not conform to {rm_type}", describe(instance)),
            );
            return walk.out;
        }
        if let Some(id) = node_id_of(instance)
            && !self.root_admits(id)
        {
            walk.push(
                FindingKind::ArchetypeRoot,
                "/archetype_node_id",
                "",
                format!(
                    "archetype_node_id {id:?} names neither the root node {} nor template {}",
                    complex_node_id(root),
                    self.opt.archetype_id
                ),
            );
        }
        walk.complex(instance, root, "", "");
        walk.out
    }

    /// Whether `id` names the root: its node id, the template, its parent
    /// archetype, or the archetype a root `C_ARCHETYPE_ROOT` names.
    fn root_admits(&self, id: &str) -> bool {
        let root = &self.opt.definition;
        id == complex_node_id(root)
            || same_archetype(id, &self.opt.archetype_id.to_string())
            || self
                .opt
                .parent_archetype_id
                .as_deref()
                .is_some_and(|parent| same_archetype(id, parent))
            || matches!(root, CComplexObject::CArchetypeRoot(r) if same_archetype(id, &r.archetype_ref))
    }
}

/// The walk state: the findings and the terminology of the archetype whose
/// nodes are being checked.
struct Walk<'c, 'a> {
    checker: &'c InstanceChecker<'a>,
    terminology: &'a ArchetypeTerminology,
    out: Vec<InstanceFinding>,
}

impl<'a> Walk<'_, 'a> {
    fn push(
        &mut self,
        kind: FindingKind,
        instance_path: &str,
        constraint_path: &str,
        message: String,
    ) {
        self.out.push(InstanceFinding {
            kind,
            instance_path: instance_path.to_owned(),
            constraint_path: constraint_path.to_owned(),
            message,
        });
    }

    /// A walk of one candidate match that shares this walk's context and
    /// keeps its findings apart.
    fn trial(&self) -> Walk<'_, 'a> {
        Walk {
            checker: self.checker,
            terminology: self.terminology,
            out: Vec::new(),
        }
    }

    /// Whether the dynamic type of `value` conforms to `rm_type`: its `_type`,
    /// or the static type when it states none (`AOM2/master04.2` §`Rm_type_name`).
    fn type_admits(&self, value: &Value, rm_type: &str) -> bool {
        let Some(object) = value.as_object() else {
            return false;
        };
        match object.get("_type").and_then(Value::as_str) {
            None => true,
            Some(dynamic) => {
                normalised(dynamic) == normalised(rm_type)
                    || self.checker.model.conforms(dynamic, rm_type) == Some(true)
            }
        }
    }

    /// Checks the attributes `cco` constrains on the object `value`.
    fn complex(&mut self, value: &Value, cco: &CComplexObject, ipath: &str, cpath: &str) {
        let Some(object) = value.as_object() else {
            return;
        };
        let static_type = complex_rm_type(cco);
        let dynamic = object
            .get("_type")
            .and_then(Value::as_str)
            .unwrap_or(static_type);
        for attr in complex_attributes(cco) {
            self.attribute(object, attr, dynamic, static_type, ipath, cpath);
        }
        for removed in self.checker.prohibited {
            let Some(name) = removed
                .strip_prefix(cpath)
                .and_then(|rest| rest.strip_prefix('/'))
                .filter(|name| !name.contains('/'))
            else {
                continue;
            };
            if present(object, name).is_some() {
                self.push(
                    FindingKind::Existence,
                    &pointer(ipath, name),
                    removed,
                    format!("attribute {name} is removed by existence matches {{0}}"),
                );
            }
        }
    }

    /// Checks one constrained attribute of `object`.
    fn attribute(
        &mut self,
        object: &Map<String, Value>,
        attr: &CAttribute,
        dynamic: &str,
        static_type: &str,
        ipath: &str,
        cpath: &str,
    ) {
        let name = attr.rm_attribute_name.as_str();
        let apath = format!("{cpath}/{name}");
        let iapath = pointer(ipath, name);
        let model = self.checker.model;
        let rm_attr = model
            .attribute(dynamic, name)
            .or_else(|| model.attribute(static_type, name));
        let existence = attr.existence.as_ref().map_or_else(
            || {
                rm_attr
                    .as_ref()
                    .map_or(Bounds::new(0, Some(1)), |a| a.existence)
            },
            bounds,
        );
        let Some(member) = present(object, name) else {
            if existence.lower >= 1 {
                self.push(
                    FindingKind::Existence,
                    &iapath,
                    &apath,
                    format!("mandatory attribute {name} is absent"),
                );
            }
            return;
        };
        if existence.upper == Some(0) {
            self.push(
                FindingKind::Existence,
                &iapath,
                &apath,
                format!("attribute {name} is present against existence {{0}}"),
            );
            return;
        }
        let children = attr.children.as_deref().unwrap_or_default();
        let multiple = attr.is_multiple || rm_attr.as_ref().is_some_and(|a| a.is_multiple);
        if !multiple {
            if !children.is_empty() {
                let matched = self.member(member, children, &iapath, &apath);
                self.occurrences(children, &[matched], attr, static_type, &iapath, &apath);
            }
            return;
        }
        let Some(items) = member.as_array() else {
            self.push(
                FindingKind::Type,
                &iapath,
                &apath,
                format!("container attribute {name} holds {}", describe(member)),
            );
            return;
        };
        let cardinality = attr
            .cardinality
            .as_ref()
            .map(|c| bounds(&c.interval))
            .or_else(|| rm_attr.as_ref().and_then(|a| a.cardinality));
        if let Some(card) = cardinality
            && !admits_count(card, items.len())
        {
            self.push(
                FindingKind::Cardinality,
                &iapath,
                &apath,
                format!(
                    "{name} holds {} members against cardinality {}",
                    items.len(),
                    display_bounds(card)
                ),
            );
        }
        if children.is_empty() {
            return;
        }
        let matched: Vec<Option<usize>> = items
            .iter()
            .enumerate()
            .map(|(i, item)| self.member(item, children, &pointer(&iapath, &i.to_string()), &apath))
            .collect();
        self.occurrences(children, &matched, attr, static_type, &iapath, &apath);
    }

    /// Reports each child node whose matched member count is outside its
    /// effective occurrences (`AOM2/master04.5` §Occurrences inferencing rules).
    fn occurrences(
        &mut self,
        children: &[CObject],
        matched: &[Option<usize>],
        attr: &CAttribute,
        owner_type: &str,
        iapath: &str,
        apath: &str,
    ) {
        for (index, child) in children.iter().enumerate() {
            let count = matched.iter().filter(|m| **m == Some(index)).count();
            let occ = effective_occurrences(child, attr, owner_type, self.checker.model);
            if !admits_count(occ, count) {
                self.push(
                    FindingKind::Occurrences,
                    iapath,
                    &node_path(apath, child),
                    format!(
                        "{count} members match {} against occurrences {}",
                        node_label(child),
                        display_bounds(occ)
                    ),
                );
            }
        }
    }

    /// Matches one attribute value to one of the attribute's object nodes and
    /// checks it there, returning the index of the node it matched.
    ///
    /// A node is a candidate when the value's type conforms to it and, for a
    /// value that carries an `archetype_node_id`, its node id agrees; a value
    /// with no `archetype_node_id` is matched by type alone. The first
    /// candidate the value satisfies wins, else the first candidate's findings
    /// are reported.
    fn member(
        &mut self,
        item: &Value,
        children: &[CObject],
        ipath: &str,
        apath: &str,
    ) -> Option<usize> {
        let id = node_id_of(item);
        let typed: Vec<usize> = children
            .iter()
            .enumerate()
            .filter(|(_, c)| self.kind_admits(item, c))
            .map(|(i, _)| i)
            .collect();
        let candidates: Vec<usize> = typed
            .iter()
            .copied()
            .filter(|i| {
                children
                    .get(*i)
                    .is_some_and(|c| id.is_none_or(|id| self.id_admits(id, c)))
            })
            .collect();
        let mut first: Option<(usize, Vec<InstanceFinding>)> = None;
        for index in candidates {
            let Some(child) = children.get(index) else {
                continue;
            };
            let mut trial = self.trial();
            trial.object(item, child, ipath, &node_path(apath, child));
            if trial.out.is_empty() {
                return Some(index);
            }
            if first.is_none() {
                first = Some((index, trial.out));
            }
        }
        if let Some((index, findings)) = first {
            self.out.extend(findings);
            return Some(index);
        }
        self.unmatched(item, id, children, &typed, ipath, apath);
        None
    }

    /// Reports a value no object node admits.
    fn unmatched(
        &mut self,
        item: &Value,
        id: Option<&str>,
        children: &[CObject],
        typed: &[usize],
        ipath: &str,
        apath: &str,
    ) {
        let typed: Vec<&CObject> = typed.iter().filter_map(|i| children.get(*i)).collect();
        let Some(id) = id.filter(|_| !typed.is_empty()) else {
            let expected: Vec<String> = children.iter().map(node_label).collect();
            self.push(
                FindingKind::Type,
                ipath,
                apath,
                format!("{} matches none of {}", describe(item), expected.join(", ")),
            );
            return;
        };
        let kind = if typed.iter().all(|c| aom_type(c) == AomType::Slot) {
            FindingKind::Slot
        } else if typed.iter().all(|c| aom_type(c) == AomType::ArchetypeRoot) {
            FindingKind::ArchetypeRoot
        } else {
            FindingKind::NodeId
        };
        let expected: Vec<String> = typed.iter().map(|c| node_label(c)).collect();
        self.push(
            kind,
            &pointer(ipath, "archetype_node_id"),
            apath,
            format!(
                "archetype_node_id {id:?} matches none of {}",
                expected.join(", ")
            ),
        );
    }

    /// Whether `item` is of a type the object node `child` constrains.
    fn kind_admits(&self, item: &Value, child: &CObject) -> bool {
        match child {
            CObject::CComplexObjectProxy(p) => self.type_admits(item, &p.rm_type_name),
            CObject::CComplexObject(_) | CObject::ArchetypeSlot(_) => {
                self.type_admits(item, object_rm_type(child))
            }
            primitive => primitive::kind_admits(item, primitive),
        }
    }

    /// Whether the `archetype_node_id` `id` agrees with the object node `child`.
    fn id_admits(&self, id: &str, child: &CObject) -> bool {
        match child {
            CObject::CComplexObject(CComplexObject::CArchetypeRoot(r)) => {
                same_archetype(id, &r.archetype_ref)
            }
            CObject::CComplexObject(CComplexObject::CComplexObject(d)) => id == d.node_id,
            CObject::ArchetypeSlot(_) => crate::hrid::is_archetype_id(id),
            CObject::CComplexObjectProxy(p) => {
                id == p.node_id
                    || locate(&self.checker.opt.definition, &p.target_path)
                        .is_some_and(|target| id == object_node_id(target))
            }
            _ => true,
        }
    }

    /// Checks `item` against the object node `child` it matched.
    fn object(&mut self, item: &Value, child: &CObject, ipath: &str, cpath: &str) {
        match child {
            CObject::CComplexObject(CComplexObject::CComplexObject(_)) => {
                if let CObject::CComplexObject(cco) = child {
                    self.complex(item, cco, ipath, cpath);
                }
            }
            CObject::CComplexObject(cco @ CComplexObject::CArchetypeRoot(r)) => {
                let outer = self.terminology;
                self.terminology = self.component_terminology(&r.archetype_ref);
                self.complex(item, cco, ipath, cpath);
                self.terminology = outer;
            }
            CObject::ArchetypeSlot(slot) => self.slot(item, slot, ipath, cpath),
            CObject::CComplexObjectProxy(p) => {
                match locate(&self.checker.opt.definition, &p.target_path) {
                    Some(target @ CObject::CComplexObject(_)) => {
                        self.object(item, target, ipath, &p.target_path);
                    }
                    _ => self.push(
                        FindingKind::NodeId,
                        ipath,
                        cpath,
                        format!("use_node target {} is not in the template", p.target_path),
                    ),
                }
            }
            primitive => {
                if let Some(message) = primitive::violation(item, primitive, self.terminology) {
                    self.push(FindingKind::Primitive, ipath, cpath, message);
                }
            }
        }
    }

    /// Checks an object under an unfilled slot: its archetype id must be one
    /// the slot admits.
    fn slot(&mut self, item: &Value, slot: &ArchetypeSlot, ipath: &str, cpath: &str) {
        match node_id_of(item) {
            Some(id) if slot_admits(slot, id) => {}
            Some(id) => self.push(
                FindingKind::Slot,
                &pointer(ipath, "archetype_node_id"),
                cpath,
                format!("archetype {id} is not admitted by slot {}", slot.node_id),
            ),
            None => self.push(
                FindingKind::Slot,
                ipath,
                cpath,
                format!("the object in slot {} names no archetype", slot.node_id),
            ),
        }
    }

    /// The terminology of the archetype `archetype_ref` names, else the one in
    /// force.
    fn component_terminology(&self, archetype_ref: &str) -> &'a ArchetypeTerminology {
        let opt = self.checker.opt;
        let components = opt.component_terminologies.as_ref();
        components
            .and_then(|c| c.get(archetype_ref))
            .or_else(|| {
                components?
                    .iter()
                    .find(|(id, _)| same_archetype(id, archetype_ref))
                    .map(|(_, t)| t)
            })
            .unwrap_or(self.terminology)
    }
}

/// The value of attribute `name` of `object`, absent when missing or `null`.
fn present<'v>(object: &'v Map<String, Value>, name: &str) -> Option<&'v Value> {
    object.get(name).filter(|v| !v.is_null())
}

/// The `archetype_node_id` an instance object carries, if any.
fn node_id_of(value: &Value) -> Option<&str> {
    value.get("archetype_node_id").and_then(Value::as_str)
}

/// Whether two archetype ids name the same archetype: equal, or with the same
/// namespace-free identity and major version (BASE `master07-referencing`).
fn same_archetype(a: &str, b: &str) -> bool {
    a == b
        || (raw_id_lookup_key(a) == raw_id_lookup_key(b)
            && major(raw_id_version(a)) == major(raw_id_version(b))
            && !raw_id_version(a).is_empty())
}

/// The major version of a `major[.minor[.patch]]` release segment.
fn major(version: &str) -> &str {
    version.split('.').next().unwrap_or(version)
}

/// A type name compared case-insensitively with whitespace ignored
/// (`ADL2/master04.3` §Reference Model Type Matching).
fn normalised(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase()
}

/// Whether `count` lies within `b`.
fn admits_count(b: Bounds, count: usize) -> bool {
    let count = i64::try_from(count).unwrap_or(i64::MAX);
    count >= i64::from(b.lower) && b.upper.is_none_or(|u| count <= i64::from(u))
}

/// `base` extended by one RFC 6901 reference token.
fn pointer(base: &str, token: &str) -> String {
    format!("{base}/{}", token.replace('~', "~0").replace('/', "~1"))
}

/// The ADL path of the object node `child` under the attribute at `apath`; a
/// primitive node takes its attribute's path (`ADL2/master05-paths.adoc`).
fn node_path(apath: &str, child: &CObject) -> String {
    if aom_type(child).is_primitive() {
        apath.to_owned()
    } else {
        child_path(apath, object_node_id(child))
    }
}

/// The type and node id of an object node, for messages.
fn node_label(child: &CObject) -> String {
    match child {
        CObject::CComplexObject(CComplexObject::CArchetypeRoot(r)) => {
            format!("{}[{}]", r.rm_type_name, r.archetype_ref)
        }
        CObject::CComplexObject(_)
        | CObject::ArchetypeSlot(_)
        | CObject::CComplexObjectProxy(_) => {
            format!("{}[{}]", object_rm_type(child), object_node_id(child))
        }
        primitive => primitive::type_label(primitive).to_owned(),
    }
}

/// The JSON kind, and `_type` of an object, of an instance value, for messages.
fn describe(value: &Value) -> String {
    match value {
        Value::Object(o) => o.get("_type").and_then(Value::as_str).map_or_else(
            || "an object".to_owned(),
            |t| format!("an object of type {t}"),
        ),
        Value::Array(_) => "an array".to_owned(),
        Value::String(_) => "a string".to_owned(),
        Value::Number(_) => "a number".to_owned(),
        Value::Bool(_) => "a boolean".to_owned(),
        Value::Null => "null".to_owned(),
    }
}
