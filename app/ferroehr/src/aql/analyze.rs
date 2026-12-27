// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Path analysis + typing against the generated RM model
//! (`openehr_rm::v1_2::model`) — the AQL planner's oracle.
//!
//! Every identified path splits into structure hops, attribute steps whose node
//! is a structure type ([`crate::storage::structure::is_structure_type`])
//! ending at the deepest node-row anchor, and a fragment suffix inside that
//! anchor's `data`. The split is unambiguous because the node codec prunes
//! every structure-typed child out of a fragment.

use openehr_query::ast::{
    ArchetypePredicate,
    IdentifiedPath,
    NodeNameConstraint,
    NodePredicate,
    ObjectPath,
    PathPredicate,
    PathPredicateOperand,
    Primitive,
    StandardPredicate,
    // PathPart intentionally not imported: parts are walked via ObjectPath.
};
use openehr_query::lexer::CompOp;
use openehr_rm::v1_2::model;
use std::collections::HashMap;

use super::error::{AnalysisError, AqlError, AqlFeatureError};
use super::ir::{
    ArchetypeConstraint, Bind, Coercion, EhrField, FragmentStep, LeafPath, NameConstraint,
    NodeConstraint, PathTarget, SUBJECT_IS_SELF, SourceId, StdPredicate, StructureStep, TypeSet,
    TypedLit,
};
use super::sql::class::{DATE_TIME_TYPES, text_member};

/// The variable → source bindings gathered from the FROM clause. Built by
/// [`super::lower`]; consumed here to resolve identified-path roots.
#[derive(Debug, Default)]
pub(crate) struct Bindings {
    vars: HashMap<String, Binding>,
    /// The ACTIVE `spec_profile` — path resolution refuses classes/attributes
    /// the selected released generation does not define (a conformant server
    /// of that generation would answer "unknown", and answering rows instead
    /// would silently overclaim the profile).
    pub(crate) profile: crate::config::profile::SpecProfile,
}

/// One FROM variable binding.
#[derive(Debug, Clone)]
pub(crate) struct Binding {
    pub source: SourceId,
    pub kind: BindingKind,
}

/// What a bound variable resolves to.
#[derive(Debug, Clone)]
pub(crate) enum BindingKind {
    /// An `EHR` variable.
    Ehr,
    /// An RM structure-class variable, carrying its concrete type set.
    Rm(TypeSet),
    /// A `VERSION` variable.
    Version,
    /// A `VERSIONED_OBJECT` variable.
    VersionedObject,
}

impl Bindings {
    /// Variable names are not case-sensitive (QUERY master03
    /// §Variables/Syntax) — bindings key on the case-folded name.
    pub(crate) fn insert(&mut self, var: &str, binding: Binding) {
        self.vars.insert(var.to_ascii_lowercase(), binding);
    }

    pub(crate) fn contains(&self, var: &str) -> bool {
        self.vars.contains_key(&var.to_ascii_lowercase())
    }

    fn get(&self, var: &str) -> Option<&Binding> {
        self.vars.get(&var.to_ascii_lowercase())
    }
}

/// Resolve an identified path to a typed [`PathTarget`].
pub(crate) fn analyze_path(
    path: &IdentifiedPath,
    bindings: &Bindings,
) -> Result<PathTarget, AqlError> {
    let binding = bindings
        .get(&path.root)
        .ok_or_else(|| AnalysisError::UnknownVariable(path.root.clone()))?;
    let source = binding.source;
    match &binding.kind {
        BindingKind::Ehr => analyze_ehr_path(source, path, bindings.profile),
        BindingKind::Version => {
            match super::version_path::analyze_attestation_path(source, path, bindings.profile)? {
                Some(leaf) => Ok(PathTarget::Attestations {
                    leaf: Box::new(leaf),
                    last: false,
                }),
                None => Ok(PathTarget::Version {
                    source,
                    field: super::version_path::resolve_version_field(path.path.as_ref())?,
                }),
            }
        }
        BindingKind::VersionedObject => Ok(PathTarget::Version {
            source,
            field: super::version_path::resolve_versioned_object_field(path.path.as_ref())?,
        }),
        BindingKind::Rm(types) => {
            let root_predicate = path
                .predicate
                .as_ref()
                .map(|p| resolve_node_predicate(p, types, bindings.profile))
                .transpose()?;
            let leaf = analyze_rm_path(
                source,
                types,
                root_predicate,
                path.path.as_ref(),
                bindings.profile,
            )?;
            Ok(PathTarget::Data(Box::new(leaf)))
        }
    }
}

/// The RM-path split: walk `object_path` from `root_types`, classifying each
/// step as a structure hop or a fragment step.
pub(super) fn analyze_rm_path(
    source: SourceId,
    root_types: &TypeSet,
    root_predicate: Option<NodeConstraint>,
    object_path: Option<&ObjectPath>,
    profile: crate::config::profile::SpecProfile,
) -> Result<LeafPath, AqlError> {
    let mut anchor: Vec<StructureStep> = Vec::new();
    let mut fragment: Vec<FragmentStep> = Vec::new();
    let mut in_fragment = false;
    let mut current = root_types.clone();
    // The candidate types of the *parent* of the final step, and the final
    // attribute name — used to coerce a `.../value` leaf under a date/time DV
    // parent to `Temporal` (its `value` is an ISO-8601 String; QUERY §Built-in
    // Types/Dates and Times).
    let mut parent_types = current.clone();
    let mut last_name: Option<String> = None;

    if let Some(op) = object_path {
        for part in &op.parts {
            parent_types = current.clone();
            last_name = Some(part.name.clone());
            let (step_types, is_multi) = resolve_attribute(&current, &part.name, profile)?;
            if part.predicate.is_some() && is_computed(&current, &part.name) {
                return Err(AnalysisError::TypeMismatch(format!(
                    "`{}` is a function of the RM and takes no predicate",
                    part.name
                ))
                .into());
            }
            let predicate = part
                .predicate
                .as_ref()
                .map(|p| resolve_node_predicate(p, &step_types, profile))
                .transpose()?;

            let is_hop = !in_fragment
                && !step_types.is_empty()
                && step_types
                    .names()
                    .iter()
                    .all(|t| crate::storage::structure::is_structure_type(t));

            if is_hop {
                anchor.push(StructureStep {
                    attribute: part.name.clone(),
                    node_types: step_types.clone(),
                    predicate,
                    multi_valued: is_multi,
                });
            } else {
                in_fragment = true;
                fragment.push(FragmentStep {
                    name: part.name.clone(),
                    predicate,
                    multi_valued: is_multi,
                });
            }
            current = step_types;
        }
    }

    let coercion = leaf_coercion(&parent_types, last_name.as_deref(), &current);
    let dated = may_be_dated(&parent_types, last_name.as_deref(), coercion);
    Ok(LeafPath {
        source,
        root_predicate,
        anchor,
        fragment,
        types: current,
        coercion,
        dated,
    })
}

/// The [`Coercion`] of a leaf of `types` reached by the attribute `last` on a
/// parent of `parent_types`: the `value` of a date/time data value is
/// temporal (its ISO 8601 String; QUERY master03 §Dates and Times), any other
/// leaf is classified by its own types.
fn leaf_coercion(parent_types: &TypeSet, last: Option<&str>, types: &TypeSet) -> Coercion {
    if last == Some("value") && all_date_time(parent_types) {
        Coercion::Temporal
    } else {
        classify(types)
    }
}

/// Whether the leaf read under `coercion` by the attribute `last` on a parent of
/// `parent_types` is the `value` of a date/time in some rows and of another
/// data value in others ([`LeafPath::dated`]).
fn may_be_dated(parent_types: &TypeSet, last: Option<&str>, coercion: Coercion) -> bool {
    coercion == Coercion::Raw
        && last == Some("value")
        && DATE_TIME_TYPES.iter().any(|t| parent_types.contains(t))
}

/// The path of the string `target` stands for in a comparison or an order when
/// it names a whole text, code or identifier ([`text_member`]), as
/// `c/name/value` for `c/name`; any other path unchanged.
///
/// With `rendition`, for `LIKE` and the string functions, a whole date/time or
/// duration stands for its ISO 8601 text too: QUERY master03 §LIKE takes data
/// that "has a String representation", as in its own example
/// `c/context/start_time LIKE '2019-0?-*'`.
pub(crate) fn as_text(mut target: PathTarget, rendition: bool) -> PathTarget {
    let (PathTarget::Data(leaf)
    | PathTarget::EhrStatus(leaf)
    | PathTarget::Attestations { leaf, .. }) = &mut target
    else {
        return target;
    };
    let iso = rendition && (all_date_time(&leaf.types) || leaf.types.names() == ["DV_DURATION"]);
    let Some(member) = text_member(leaf.types.names()).or(iso.then_some("value")) else {
        return target;
    };
    let string = TypeSet::single("String");
    leaf.coercion = leaf_coercion(&leaf.types, Some(member), &string);
    leaf.types = string;
    leaf.fragment.push(FragmentStep {
        name: member.to_owned(),
        predicate: None,
        multi_valued: false,
    });
    target
}

/// How the leaf of an object path compares, as the same `WHERE` path does.
struct LeafTyping {
    types: TypeSet,
    coercion: Coercion,
    /// Whether the leaf may be the `value` of a date/time ([`LeafPath::dated`]).
    dated: bool,
    /// Whether the path crosses a list.
    multi_valued: bool,
}

/// The typing of the leaf an object path of attribute `names` reaches from a
/// node of `node_types`, the one a `WHERE` path gets ([`analyze_rm_path`]).
///
/// # Errors
/// [`AnalysisError::UnresolvableAttribute`] or
/// [`AnalysisError::AttributeNotInProfile`] for a step the RM does not define
/// on the candidate types.
fn leaf_typing(
    node_types: &TypeSet,
    names: &[String],
    profile: crate::config::profile::SpecProfile,
) -> Result<LeafTyping, AqlError> {
    let mut parent = node_types.clone();
    let mut current = node_types.clone();
    let mut multi = false;
    for name in names {
        parent = current;
        let (types, container) = resolve_attribute(&parent, name, profile)?;
        current = types;
        multi |= container;
    }
    let coercion = leaf_coercion(&parent, names.last().map(String::as_str), &current);
    Ok(LeafTyping {
        dated: may_be_dated(&parent, names.last().map(String::as_str), coercion),
        types: current,
        coercion,
        multi_valued: multi,
    })
}

/// The attribute `attr` of the class `ty`, or its function `attr` when a path
/// may read that one ([`SUBJECT_IS_SELF`]).
///
/// AQL takes its paths from the BASE Architecture Overview, whose paths follow
/// "attribute and function names" of the RM (§Paths within Top-level
/// Structures); any other function stays an unknown attribute here.
fn path_attribute(ty: &str, attr: &str) -> Option<&'static model::RmAttribute> {
    model::attribute(ty, attr).or_else(|| {
        (attr == SUBJECT_IS_SELF)
            .then(|| model::computed_attribute(ty, attr))
            .flatten()
    })
}

/// Whether `attr` is a function on a type of `types`.
fn is_computed(types: &TypeSet, attr: &str) -> bool {
    types
        .names()
        .iter()
        .any(|ty| model::attribute(ty, attr).is_none() && path_attribute(ty, attr).is_some())
}

/// Resolve `attr` across every concrete type in `current`, returning the union
/// of concrete declared types and whether the attribute is a container on any
/// of them.
fn resolve_attribute(
    current: &TypeSet,
    attr: &str,
    profile: crate::config::profile::SpecProfile,
) -> Result<(TypeSet, bool), AqlError> {
    let mut resolved: Vec<String> = Vec::new();
    let mut multi = false;
    let mut any = false;
    let mut any_in_profile = false;
    for ty in current.names() {
        if let Some(a) = path_attribute(ty, attr) {
            any = true;
            if profile_defines_attribute(profile, ty, attr) {
                any_in_profile = true;
            }
            if matches!(a.container, model::Container::List | model::Container::Set) {
                multi = true;
            }
            resolved.extend(expand_type(a.declared_type));
        }
    }
    if !any {
        return Err(AnalysisError::UnresolvableAttribute {
            attribute: attr.to_owned(),
            on: describe_types(current),
        }
        .into());
    }
    // The attribute resolves in the development model but the ACTIVE released
    // generation defines it on none of the candidate classes: a conformant
    // server of that generation answers "unknown attribute", so this one does
    // too — planning it against the superset model would silently overclaim
    // the profile.
    if !any_in_profile {
        return Err(AnalysisError::AttributeNotInProfile {
            attribute: attr.to_owned(),
            on: describe_types(current),
            profile: profile.as_str(),
            generation: profile.rm().spec_version(),
        }
        .into());
    }
    Ok((TypeSet::new(resolved), multi))
}

/// Does the ACTIVE profile's RM generation define `attr` on `ty` (or on any
/// ancestor `ty` inherits it from)?
fn profile_defines_attribute(
    profile: crate::config::profile::SpecProfile,
    ty: &str,
    attr: &str,
) -> bool {
    match profile {
        crate::config::profile::SpecProfile::Development => true,
        crate::config::profile::SpecProfile::Stable => {
            openehr_rm::v1_1::model::attribute(ty, attr).is_some()
                || (attr == SUBJECT_IS_SELF
                    && openehr_rm::v1_1::model::computed_attribute(ty, attr).is_some())
        }
    }
}

/// Does the ACTIVE profile's RM generation define class `name`?
pub(crate) fn profile_defines_class(
    profile: crate::config::profile::SpecProfile,
    name: &str,
) -> bool {
    match profile {
        crate::config::profile::SpecProfile::Development => true,
        crate::config::profile::SpecProfile::Stable => {
            openehr_rm::v1_1::model::class(name).is_some()
        }
    }
}

/// Expand a declared type name to its concrete descendant set. A BASE
/// foundation type (a primitive, `Any`, an interval or ISO 8601 value) or a
/// name outside the model is kept verbatim as a singleton: it is a value
/// type, not substitutable RM content.
fn expand_type(name: &str) -> Vec<String> {
    if model::class(name).is_some() && !model::is_foundation_type(name) {
        model::descendants(name)
            .iter()
            .map(|s| (*s).to_owned())
            .collect()
    } else {
        vec![name.to_owned()]
    }
}

fn describe_types(types: &TypeSet) -> String {
    match types.names() {
        [only] => only.clone(),
        names => format!("any of {{{}}}", names.join(", ")),
    }
}

/// The leaf-value category used to pick a [`Coercion`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cat {
    Num,
    Temporal,
    Bool,
    Text,
}

/// Classify a single type name into a leaf category, or `None` for
/// unknown/structural types.
fn categorize(name: &str) -> Option<Cat> {
    match name {
        // NOTE: RM `data_types` master06 §Quantity package makes a `DV_DURATION` a `DV_AMOUNT`,
        // ordered by its magnitude in seconds, and no AQL literal is a duration (QUERY master03).
        "Integer" | "Integer64" | "Real" | "Double" | "DV_QUANTITY" | "DV_COUNT" | "DV_ORDINAL"
        | "DV_SCALE" | "DV_PROPORTION" | "DV_AMOUNT" | "DV_QUANTIFIED" | "DV_DURATION" => {
            Some(Cat::Num)
        }
        "DV_DATE" | "DV_TIME" | "DV_DATE_TIME" | "DV_TEMPORAL" => Some(Cat::Temporal),
        "Boolean" | "DV_BOOLEAN" => Some(Cat::Bool),
        "String" | "DV_TEXT" | "DV_CODED_TEXT" | "DV_IDENTIFIER" | "DV_URI" | "DV_EHR_URI"
        | "DV_PARSABLE" | "CODE_PHRASE" => Some(Cat::Text),
        _ => None,
    }
}

/// Whether every type in the set is a date/time DV type (a non-empty set of
/// `DV_DATE`/`DV_TIME`/`DV_DATE_TIME`/`DV_TEMPORAL`), whose `value` String
/// QUERY master03 §Dates and Times lets the processor type as a date/time
/// quantity. A `DV_DURATION` is not one of the three, so its `value` stays a
/// String, ordered and compared as text (§ORDER BY).
fn all_date_time(types: &TypeSet) -> bool {
    !types.is_empty()
        && types.names().iter().all(|t| {
            matches!(
                t.as_str(),
                "DV_DATE" | "DV_TIME" | "DV_DATE_TIME" | "DV_TEMPORAL"
            )
        })
}

/// Decide the [`Coercion`] for a candidate leaf type set: a single uniform
/// category maps to its coercion; anything mixed or unknown is
/// [`Coercion::Raw`] (a guarded runtime dispatch — never a silent wrong-type
/// comparison; design §Coercion table).
fn classify(types: &TypeSet) -> Coercion {
    if types.is_empty() {
        return Coercion::Raw;
    }
    let mut cat: Option<Cat> = None;
    for name in types.names() {
        match categorize(name) {
            Some(c) if cat.is_none() => cat = Some(c),
            Some(c) if cat == Some(c) => {}
            _ => return Coercion::Raw,
        }
    }
    match cat {
        Some(Cat::Num) => Coercion::Magnitude,
        Some(Cat::Temporal) => Coercion::Temporal,
        Some(Cat::Bool) => Coercion::Boolean,
        Some(Cat::Text) => Coercion::Text,
        None => Coercion::Raw,
    }
}

// ── EHR / VERSION field resolution ───────────────────────────────────────────

/// Resolve an identified path rooted at an `EHR` variable. `e/ehr_status[/...]`
/// addresses the EHR's current `EHR_STATUS` versioned object (a *separate* VO —
/// RM 1.2.0 `EHR.ehr_status`), which is not a node on the EHR; the residual path
/// below `ehr_status` is analysed against `EHR_STATUS` and carried as a
/// [`PathTarget::EhrStatus`] the SQL package resolves via an engine-level join.
/// Every other EHR attribute (`ehr_id`, `time_created`, `system_id`) is a scalar
/// field resolved directly.
fn analyze_ehr_path(
    source: SourceId,
    path: &IdentifiedPath,
    profile: crate::config::profile::SpecProfile,
) -> Result<PathTarget, AqlError> {
    let heads_ehr_status = path
        .path
        .as_ref()
        .and_then(|op| op.parts.first())
        .is_some_and(|p| p.name == "ehr_status");
    if !heads_ehr_status {
        return Ok(PathTarget::Ehr {
            source,
            field: resolve_ehr_field(path.path.as_ref())?,
        });
    }
    // `EHR_STATUS` is a singleton VO per EHR, not a filterable node set, so a
    // predicate on the EHR variable (`e[...]/ehr_status`) or on `ehr_status`
    // itself (`e/ehr_status[...]`) is a typed reject (never a wrong result).
    if path.predicate.is_some() {
        return Err(AqlFeatureError::UnsupportedEhrStatusPath(
            "predicate on the EHR variable".to_owned(),
        )
        .into());
    }
    let Some(op) = path.path.as_ref() else {
        // Unreachable in practice: this branch is entered only for
        // `e/ehr_status…` heads, which always carry a path; reject typed
        // rather than panic.
        return Err(AqlFeatureError::UnsupportedEhrStatusPath(
            "missing ehr_status path".to_owned(),
        )
        .into());
    };
    if op
        .parts
        .first()
        .is_some_and(|part| part.predicate.is_some())
    {
        return Err(AqlFeatureError::UnsupportedEhrStatusPath(
            "predicate on ehr_status".to_owned(),
        )
        .into());
    }
    // The residual path below `ehr_status`, analysed against EHR_STATUS. Empty ⇒
    // the whole EHR_STATUS object.
    let mut rest = op.clone();
    rest.parts.remove(0);
    let rest_ref = if rest.parts.is_empty() {
        None
    } else {
        Some(&rest)
    };
    let ehr_status = TypeSet::new(vec!["EHR_STATUS".to_owned()]);
    let leaf = analyze_rm_path(source, &ehr_status, None, rest_ref, profile)?;
    Ok(PathTarget::EhrStatus(Box::new(leaf)))
}

fn resolve_ehr_field(object_path: Option<&ObjectPath>) -> Result<EhrField, AqlError> {
    let Some(op) = object_path else {
        return Ok(EhrField::Whole);
    };
    let head = op.parts.first().map(|p| p.name.as_str());
    match head {
        Some("ehr_id") => Ok(EhrField::EhrId),
        Some("system_id") => Ok(EhrField::SystemId),
        Some("time_created") => Ok(EhrField::TimeCreated),
        Some(other) => Err(AnalysisError::UnresolvableAttribute {
            attribute: other.to_owned(),
            on: "EHR".to_owned(),
        }
        .into()),
        None => Ok(EhrField::Whole),
    }
}

// ── predicate resolution ─────────────────────────────────────────────────────

/// Resolve an EHR class-predicate `[ehr_id/value=$id]` to its field + value.
pub(crate) fn resolve_ehr_predicate(
    sp: &StandardPredicate,
) -> Result<(EhrField, CompOp, Bind), AqlError> {
    let parts: Vec<&str> = sp.path.parts.iter().map(|p| p.name.as_str()).collect();
    let field = match parts.as_slice() {
        ["ehr_id", ..] => EhrField::EhrId,
        ["system_id", ..] => EhrField::SystemId,
        ["time_created", ..] => EhrField::TimeCreated,
        _ => {
            return Err(AnalysisError::UnresolvableAttribute {
                attribute: parts.join("/"),
                on: "EHR".to_owned(),
            }
            .into());
        }
    };
    Ok((field, sp.op, bind_from_operand(&sp.operand)?))
}

/// Resolve an AST [`PathPredicate`] on a node of `node_types` into a typed
/// [`NodeConstraint`], each standard predicate typed as the same comparison
/// in `WHERE` would be (QUERY master03 §Standard predicate).
///
/// # Errors
/// [`AqlError`] for a malformed operand or a predicate path the RM does not
/// define on `node_types`.
pub(crate) fn resolve_node_predicate(
    pred: &PathPredicate,
    node_types: &TypeSet,
    profile: crate::config::profile::SpecProfile,
) -> Result<NodeConstraint, AqlError> {
    let mut out = NodeConstraint::default();
    let node = NodeTyping {
        types: node_types,
        profile,
    };
    match pred {
        PathPredicate::Standard(sp) => apply_standard(sp, &node, &mut out)?,
        PathPredicate::Archetype(ap) => {
            out.ask_archetype(match ap {
                ArchetypePredicate::Hrid(h) => ArchetypeConstraint::Archetype(h.clone()),
                ArchetypePredicate::Parameter(p) => ArchetypeConstraint::Param(param_name(p)),
            });
        }
        PathPredicate::Node(np) => apply_node(np, &node, &mut out)?,
    }
    Ok(out)
}

/// The node a predicate constrains: its candidate types and the active
/// profile its paths resolve under.
struct NodeTyping<'t> {
    types: &'t TypeSet,
    profile: crate::config::profile::SpecProfile,
}

fn apply_standard(
    sp: &StandardPredicate,
    node: &NodeTyping<'_>,
    out: &mut NodeConstraint,
) -> Result<(), AqlError> {
    if sp.path.parts.iter().any(|part| part.predicate.is_some()) {
        return Err(AnalysisError::TypeMismatch(
            "a predicate on a step inside another predicate is not supported; write the inner \
             list as a step of the path, as in `EXISTS list/inner[a = 'x' AND b = 'y']`"
                .to_owned(),
        )
        .into());
    }
    let mut parts: Vec<String> = sp.path.parts.iter().map(|p| p.name.clone()).collect();
    let value = bind_from_operand(&sp.operand)?;
    // `name/value = <text|param>` is the common name shortcut.
    if sp.op == CompOp::Eq && parts == ["name", "value"] {
        out.ask_name(match value {
            Bind::Literal(TypedLit::String(s)) => NameConstraint::Value(s),
            Bind::Param(p) => NameConstraint::Param(p),
            other @ Bind::Literal(_) => {
                return Err(AnalysisError::TypeMismatch(format!(
                    "name/value must be a string or parameter, got {other:?}"
                ))
                .into());
            }
        });
        return Ok(());
    }
    // `archetype_node_id = <code|hrid>` is the standard-predicate form of the
    // archetype/node shortcut predicates (master03 §Archetype predicate). Which
    // of the two the operand is comes from the RM's own reading of
    // `LOCATABLE.archetype_node_id` (`openehr_rm::v1_2::paths`), never a leader
    // guess.
    if sp.op == CompOp::Eq
        && parts == ["archetype_node_id"]
        && let Bind::Literal(TypedLit::String(s)) = &value
    {
        out.ask_archetype(if openehr_rm::v1_2::paths::is_archetype_root_node_id(s) {
            ArchetypeConstraint::Archetype(s.clone())
        } else if openehr_rm::v1_2::paths::archetype_node_id_is_term_code(s) {
            ArchetypeConstraint::NodeCode(s.clone())
        } else {
            return Err(AnalysisError::MalformedArchetypeNodeId(s.clone()).into());
        });
        return Ok(());
    }
    let mut leaf = leaf_typing(node.types, &parts, node.profile)?;
    if let Some(member) = text_member(leaf.types.names()) {
        parts.push(member.to_owned());
        leaf.types = TypeSet::single("String");
    }
    out.standard.push(StdPredicate {
        path: parts,
        op: sp.op,
        value,
        types: leaf.types,
        coercion: leaf.coercion,
        dated: leaf.dated,
        multi_valued: leaf.multi_valued,
    });
    Ok(())
}

/// Adds what `np` asks to `out`, all of which must hold. The parser binds `AND`
/// tighter than `OR` (QUERY `AqlParser.g4`, `nodePredicate`), so an `OR` is a
/// group of whole `AND` terms.
fn apply_node(
    np: &NodePredicate,
    node: &NodeTyping<'_>,
    out: &mut NodeConstraint,
) -> Result<(), AqlError> {
    match np {
        NodePredicate::Code { code, name } => {
            out.ask_archetype(ArchetypeConstraint::NodeCode(code.clone()));
            if let Some(n) = name {
                out.ask_name(resolve_node_name(n));
            }
            Ok(())
        }
        NodePredicate::Archetype { hrid, name } => {
            out.ask_archetype(ArchetypeConstraint::Archetype(hrid.clone()));
            if let Some(n) = name {
                out.ask_name(resolve_node_name(n));
            }
            Ok(())
        }
        NodePredicate::Parameter(p) => {
            out.ask_archetype(ArchetypeConstraint::Param(param_name(p)));
            Ok(())
        }
        NodePredicate::Standard(sp) => apply_standard(sp, node, out),
        NodePredicate::MatchesRegex { .. } => Err(AqlFeatureError::RegexNodePredicate.into()),
        NodePredicate::And(a, b) => {
            apply_node(a, node, out)?;
            apply_node(b, node, out)
        }
        NodePredicate::Or(a, b) => {
            let mut members = Vec::new();
            for side in [a, b] {
                let mut member = NodeConstraint::default();
                apply_node(side, node, &mut member)?;
                members.push(member);
            }
            out.any_of.push(members);
            Ok(())
        }
    }
}

pub(super) fn resolve_node_name(n: &NodeNameConstraint) -> NameConstraint {
    match n {
        NodeNameConstraint::String(s) => NameConstraint::Value(s.clone()),
        NodeNameConstraint::Parameter(p) => NameConstraint::Param(param_name(p)),
        NodeNameConstraint::TermCode(c) => parse_name_term_code(c),
        // A bare at/id-code as the name operand is a term from the archetype's
        // own terminology — the canonical expansion asserts
        // `terminology_id/value = 'local'` (QUERY master03 §Node predicate).
        NodeNameConstraint::Code(c) => NameConstraint::TermCode {
            terminology: "local".to_owned(),
            code: c.clone(),
        },
    }
}

/// Decompose a `terminology::code|value|` name term-code lexeme into its
/// matching parts (QUERY master03 §Node predicate): the part before `::` is
/// the terminology id (an optional `(version)` suffix stays part of it), the
/// part after is the code string, and a trailing `|value|` is informational
/// only — it takes no part in matching and is dropped.
fn parse_name_term_code(raw: &str) -> NameConstraint {
    let (terminology, rest) = match raw.split_once("::") {
        Some((t, r)) => (t, r),
        // The lexer guarantees `::` is present; keep a lossless fallback.
        None => ("local", raw),
    };
    let code = match rest.split_once('|') {
        Some((c, _informational)) => c,
        None => rest,
    };
    NameConstraint::TermCode {
        terminology: terminology.to_owned(),
        code: code.to_owned(),
    }
}

/// Convert a path-predicate operand to a [`Bind`]. A path operand (rare in a
/// standard predicate RHS) is rejected as a type mismatch — the SQL package
/// handles path-vs-path comparisons only in the WHERE clause, not in predicates.
pub(super) fn bind_from_operand(operand: &PathPredicateOperand) -> Result<Bind, AqlError> {
    match operand {
        PathPredicateOperand::Primitive(p) => Ok(Bind::Literal(typed_lit(p))),
        PathPredicateOperand::Parameter(p) => Ok(Bind::Param(param_name(p))),
        PathPredicateOperand::Code(c) => Ok(Bind::Literal(TypedLit::String(c.clone()))),
        PathPredicateOperand::Path(op) => Err(AnalysisError::TypeMismatch(format!(
            "path operand `{}` is not supported in a predicate right-hand side",
            op.parts
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
                .join("/")
        ))
        .into()),
    }
}

/// Normalize an AST parameter token to its bare name (the lexer keeps the
/// leading `$`; the IR and [`super::ir::Params`] key on the name without it).
pub(crate) fn param_name(raw: &str) -> String {
    raw.strip_prefix('$').unwrap_or(raw).to_owned()
}

/// Map an AST [`Primitive`] to a typed literal (temporals stay strings until a
/// comparison context retypes them; QUERY §Built-in Types/Dates and Times).
pub(crate) fn typed_lit(p: &Primitive) -> TypedLit {
    match p {
        Primitive::String(s) => TypedLit::String(s.clone()),
        Primitive::Integer(i) => TypedLit::Integer(*i),
        Primitive::Real(r) => TypedLit::Real(*r),
        Primitive::Boolean(b) => TypedLit::Boolean(*b),
        Primitive::Null => TypedLit::Null,
    }
}
