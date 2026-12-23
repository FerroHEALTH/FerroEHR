// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Example instances of a [`WebTemplate`] (the `adl1.4/{id}/example` endpoint).
//!
//! [`example_composition_tree`] at a [`DetailLevel`], [`example_party`] and
//! [`example_instance`], each built from a FLAT document. `Required` and
//! `Medium` are committable; populated leaves grow `required ⊆ medium ⊆ complete`.
//!
//! NOTE: ITS-REST says example generation is non-normative ("vendors may
//! produce different results"); `PARTY_*` leaves are skipped rather than
//! invented.

#![expect(
    clippy::disallowed_types,
    reason = "canonical JSON / Simplified Formats operate on the wire value by definition \
              (ITS-JSON; ITS-REST Simplified Formats) — serde_json::Value IS the subject matter \
              (#1694)"
)]

use std::collections::{BTreeMap, BTreeSet, HashSet};

use openehr_rm::v1_2::access::RmObject;
use openehr_rm::v1_2::paths::{PathSegment, RmPath};
use serde_json::{Map, Value, json};

use crate::flat::build::{BuildOptions, composition_tree, structural_from};
use crate::flat::error::FlatError;
use crate::flat::identity::{recorded_archetype_id, stamp_archetype_details};
use crate::flat::instance::matches;
use crate::flat::typed::{self, Build, Obj};
use crate::flat::uid::deterministic_uuid;
use crate::flat::webtemplate::constraint::WebTemplateStructuralStub;
use crate::flat::webtemplate::model::{
    WebTemplate, WebTemplateInput, WebTemplateInputType, WebTemplateNode, WebTemplateRange,
};

mod interval;
mod party;
mod temporal;

/// The fixed example instant, also the `now` of the `ctx/time` default.
const EXAMPLE_DATE_TIME: &str = "2022-02-03T04:05:06Z";
const EXAMPLE_DURATION: &str = "PT1H";

/// The level of detail for a generated example (`detail_level` query parameter).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailLevel {
    /// Mandatory skeleton only; intended to be committable without adjustment.
    Required,
    /// Fully populated, one occurrence of every node (first alternative of any
    /// choice); intended to be committable without adjustment.
    Medium,
    /// `Medium` plus a second occurrence of each repeating node; not expected
    /// to be committable.
    Complete,
}

impl DetailLevel {
    /// Parses the `detail_level` query value, absent meaning
    /// [`Required`](Self::Required); any other present value is refused
    /// (ITS-REST `parameters/query/example_detail_level.yaml`).
    ///
    /// # Errors
    /// A message (→ ITS-REST `400`) for a value outside `required|medium|complete`.
    pub fn from_query(value: Option<&str>) -> Result<Self, String> {
        match value {
            None | Some("required") => Ok(Self::Required),
            Some("medium") => Ok(Self::Medium),
            Some("complete") => Ok(Self::Complete),
            Some(other) => Err(format!(
                "unsupported detail_level '{other}' (expected one of required, medium, complete)"
            )),
        }
    }
}

/// The intended use of a generated example (`type` query parameter).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExampleType {
    /// As submitted to the repository (committable; no `uid`).
    Input,
    /// As retrieved from the repository (carries a populated `uid`).
    Output,
}

impl ExampleType {
    /// Parses the `type` query value, absent meaning [`Input`](Self::Input)
    /// (ITS-REST `parameters/query/example_type.yaml`).
    ///
    /// # Errors
    /// A message (→ ITS-REST `400`) for a value outside `input|output`.
    pub fn from_query(value: Option<&str>) -> Result<Self, String> {
        match value {
            None | Some("input") => Ok(Self::Input),
            Some("output") => Ok(Self::Output),
            Some(other) => Err(format!(
                "unsupported type '{other}' (expected one of input, output)"
            )),
        }
    }
}

/// Generates an example input-form COMPOSITION from `wt` at `level`, every
/// mandatory attribute present; [`Example::apply_output_uid`] gives the output form.
///
/// # Errors
///
/// [`FlatError::NoExampleForRoot`] for a template whose root is not a
/// COMPOSITION, and the build's own [`FlatError`] should the generated document
/// not build.
pub fn example_composition(wt: &WebTemplate, level: DetailLevel) -> Result<Value, FlatError> {
    Ok(example_composition_tree(wt, level)?.to_value())
}

/// The example input-form COMPOSITION of `wt` at `level` as built, before any
/// rendering: [`ExampleComposition::to_json`] writes its canonical JSON with
/// no JSON value between.
///
/// # Errors
/// As [`example_composition`].
pub fn example_composition_tree(
    wt: &WebTemplate,
    level: DetailLevel,
) -> Result<ExampleComposition, FlatError> {
    if wt.tree.rm_type != "COMPOSITION" {
        return Err(FlatError::NoExampleForRoot {
            root: wt.tree.rm_type.clone(),
        });
    }
    let options = BuildOptions::for_template(wt);
    // The FLAT document and its tree are dropped before the fills, so the
    // example's peak holds only the built tree.
    let mut tree = {
        let flat = example_composition_flat(wt, level);
        let doc = crate::flat::sim::flat::parse_flat(&flat)?;
        drop(flat);
        composition_tree(&doc, wt, EXAMPLE_DATE_TIME, &options)?
    };
    for fill in mandatory_fills(&wt.tree)? {
        for_each_in_tree(&mut *tree, &fill.owner, &mut |obj| {
            if !obj.is_set(&fill.stub.attr) {
                obj.put(&fill.stub.attr, typed::o(fill.filler.clone_box()))?;
            }
            Ok(())
        })?;
    }
    fill_content_less_sections(&mut *tree, &wt.tree, options.rm_version)?;
    Ok(ExampleComposition(tree))
}

/// An example COMPOSITION as [`example_composition_tree`] builds it.
pub struct ExampleComposition(Obj);

impl std::fmt::Debug for ExampleComposition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ExampleComposition").finish_non_exhaustive()
    }
}

impl ExampleComposition {
    /// Sets the `uid` derived from `template_id`, the `type=output` form.
    ///
    /// # Errors
    /// [`FlatError::Rm`] should the COMPOSITION refuse the identifier.
    pub fn apply_output_uid(&mut self, template_id: &str) -> Result<(), FlatError> {
        let uid = typed::object_version_id(&output_uid(template_id), "uid")?;
        self.0.put("uid", typed::o(uid))
    }

    /// The canonical JSON text of the example.
    ///
    /// # Errors
    /// [`FlatError::Serialize`], which a built example never raises.
    pub fn to_json(&self) -> Result<String, FlatError> {
        Ok(serde_json::to_string(&typed::Rendered(&*self.0))?)
    }

    /// The canonical JSON value of the example.
    #[must_use]
    pub fn to_value(&self) -> Value {
        typed::render(&*self.0)
    }
}

/// The FLAT document [`example_composition`] builds its example from.
pub(crate) fn example_composition_flat(wt: &WebTemplate, level: DetailLevel) -> Map<String, Value> {
    let mut flat: Map<String, Value> = Map::new();

    // The context the tree does not carry as leaves.
    flat.insert("ctx/language".to_owned(), json!(wt.default_language));
    flat.insert("ctx/territory".to_owned(), json!("US"));
    flat.insert("ctx/composer_name".to_owned(), json!("Example composer"));
    if let Some(context) = wt.tree.children.iter().find(|c| c.aql_path == "/context") {
        flat.insert("ctx/time".to_owned(), json!(EXAMPLE_DATE_TIME));
        // NOTE: RM `EVENT_CONTEXT` `Participations_validity` refuses an empty list, so a
        // template that makes `participations` mandatory needs one PARTICIPATION.
        if context
            .existence
            .iter()
            .any(|ex| ex.min >= 1 && ex.path == "/context/participations")
        {
            flat.insert(
                "ctx/participation_name:0".to_owned(),
                json!("Example participant"),
            );
            flat.insert(
                "ctx/participation_function:0".to_owned(),
                json!("Example function"),
            );
        }
    }

    // The root is never forced empty.
    walk(&wt.tree, &wt.tree.id, 0, level, false, &mut flat);
    flat
}

/// Generates an example instance of a non-COMPOSITION template's root class
/// through [`crate::flat::build::build_root`].
///
/// # Errors
///
/// [`FlatError::Conversion`] for a COMPOSITION-rooted template (use
/// [`example_composition`]), and the build's own [`FlatError`].
pub fn example_root_instance(wt: &WebTemplate, level: DetailLevel) -> Result<Value, FlatError> {
    if wt.tree.rm_type == "COMPOSITION" {
        return Err(FlatError::Conversion(
            "a COMPOSITION-rooted template's example is example_composition".to_owned(),
        ));
    }
    let mut flat: Map<String, Value> = Map::new();
    walk(&wt.tree, &wt.tree.id, 0, level, false, &mut flat);
    let doc = crate::flat::sim::flat::parse_flat(&flat)?;
    let mut value = crate::flat::build::build_root(&doc, wt, &BuildOptions::for_template(wt))?;
    fill_mandatory_structures(&mut value, &wt.tree)?;
    Ok(value)
}

/// Generates an example party from a demographic template at `level`; a
/// `ROLE` gets a placeholder `performer` (1..1, `role.adoc`).
///
/// # Errors
///
/// [`FlatError::NotAPartyTemplate`] for a template whose root is not a party
/// class, [`FlatError::NoExampleIdentity`] for a party template that
/// constrains no identity, the build's own [`FlatError`], and
/// [`FlatError::PartyDecode`] should the generated party not decode as its
/// class.
pub fn example_party(wt: &WebTemplate, level: DetailLevel) -> Result<Value, FlatError> {
    let class =
        party::party_class(&wt.tree.rm_type).ok_or_else(|| FlatError::NotAPartyTemplate {
            root: wt.tree.rm_type.clone(),
        })?;
    let mut flat: Map<String, Value> = Map::new();
    walk(&wt.tree, &wt.tree.id, 0, level, false, &mut flat);
    party::satisfy_party_identities(&wt.tree, class, level, &mut flat)?;
    if class == "ROLE" {
        let root = &wt.tree.id;
        flat.insert(
            format!("{root}/performer|id"),
            json!(deterministic_uuid(&format!("{root}/performer"))),
        );
        flat.insert(format!("{root}/performer|namespace"), json!("demographic"));
        flat.insert(format!("{root}/performer|type"), json!("PERSON"));
    }
    let doc = crate::flat::sim::flat::parse_flat(&flat)?;
    let mut value = crate::flat::build::build_root(&doc, wt, &BuildOptions::for_template(wt))?;
    fill_mandatory_structures(&mut value, &wt.tree)?;
    crate::flat::build::check_party_decodes(&value, class)?;
    Ok(value)
}

/// Generates the example the template's root class admits: a COMPOSITION or a
/// party (`responses/200_Template_example_retrieved.yaml`).
///
/// # Errors
///
/// [`FlatError::NoExampleForRoot`] for a template rooted at any other class
/// (an ENTRY or a SECTION, for example), and the generators' own errors.
pub fn example_instance(wt: &WebTemplate, level: DetailLevel) -> Result<Example, FlatError> {
    if party::party_class(&wt.tree.rm_type).is_some() {
        example_party(wt, level).map(Example::Party)
    } else {
        example_composition_tree(wt, level).map(Example::Composition)
    }
}

/// A generated example: a COMPOSITION as built, or a party as its canonical
/// value.
#[derive(Debug)]
pub enum Example {
    /// An example COMPOSITION.
    Composition(ExampleComposition),
    /// An example party.
    Party(Value),
}

impl Example {
    /// Sets the `uid` derived from `template_id`, the `type=output` form.
    ///
    /// # Errors
    /// As [`ExampleComposition::apply_output_uid`].
    pub fn apply_output_uid(&mut self, template_id: &str) -> Result<(), FlatError> {
        match self {
            Self::Composition(composition) => composition.apply_output_uid(template_id),
            Self::Party(party) => {
                apply_output_uid(party, template_id);
                Ok(())
            }
        }
    }

    /// The canonical JSON value of the example.
    #[must_use]
    pub fn into_value(self) -> Value {
        match self {
            Self::Composition(composition) => composition.to_value(),
            Self::Party(party) => party,
        }
    }
}

/// Sets a `uid` derived from `template_id` on an example party, the
/// `type=output` form.
fn apply_output_uid(composition: &mut Value, template_id: &str) {
    if let Value::Object(map) = composition {
        map.insert(
            "uid".to_owned(),
            json!({
                "_type": "OBJECT_VERSION_ID",
                "value": output_uid(template_id),
            }),
        );
    }
}

/// The `uid` of the output form of the example of `template_id`.
fn output_uid(template_id: &str) -> String {
    format!("{}::example.server::1", deterministic_uuid(template_id))
}

// ── the tree walk ──────────────────────────────────────────────────────────────

/// Walks a container node, emitting the flat entries of its included leaves,
/// and returns whether it emitted any; `opt_depth` counts optional nodes on
/// the path, `force` keeps a mandatory container non-empty. A null flavour is
/// emitted only without a value (`Inv_null_flavour_indicated`).
fn walk(
    node: &WebTemplateNode,
    prefix: &str,
    opt_depth: usize,
    level: DetailLevel,
    force: bool,
    out: &mut Map<String, Value>,
) -> bool {
    if node.has_input() {
        return emit_leaf(node, prefix, out);
    }
    // NOTE: AOM 1.4 `C_STRING.valid_value`: an RM String attribute the template
    // constrains, such as `ACTIVITY.action_archetype_id`, gets a value that matches.
    if let Some(value) = node
        .string_constraint
        .as_deref()
        .and_then(constrained_string_example)
    {
        put(out, prefix, "", json!(value));
        return true;
    }

    let groups = child_groups(node);
    let cx = WalkCtx {
        prefix,
        opt_depth,
        level,
    };
    let (mut emitted, mut included) = walk_children(node, &groups, &cx, out);
    emitted |= satisfy_cardinalities(node, &groups, &mut included, &cx, out);
    emitted |= satisfy_existence(node, &groups, &mut included, &cx, out);

    // A forced (mandatory) container with nothing yet: drill its first child to a
    // leaf so the node is not emitted empty.
    if force
        && !emitted
        && let Some(child) = groups.first()
    {
        let child_prefix = format!("{prefix}/{}", child.flat_segment());
        emitted |= walk(child, &child_prefix, opt_depth, level, true, out);
    }

    if !node.null_constraints.is_empty()
        && (emitted || force)
        && !value_emitted(&groups, prefix, out)
    {
        emitted |= walk_null_flavour(&node.null_constraints, &cx, out);
    }
    if emitted || force {
        emit_statements(&node.rm_type, prefix, out);
    }
    emitted
}

/// Gives an example INSTRUCTION, ACTION or INTERVAL_EVENT the statement its
/// sender has to make (master05: `Required: yes`), where the template asked for
/// none.
fn emit_statements(rm_type: &str, prefix: &str, out: &mut Map<String, Value>) {
    let (attribute, key, suffix, value) = match rm_type {
        "INSTRUCTION" => ("/narrative", "/narrative", "", "<narrative>"),
        "ACTION" => (
            "/current_state",
            "/ism_transition/current_state",
            "code",
            "524",
        ),
        "INTERVAL_EVENT" => ("/width", "/width", "", "P0D"),
        _ => return,
    };
    let stated = out.keys().any(|given| {
        given
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/') && rest.contains(attribute))
    });
    if !stated {
        put(out, &format!("{prefix}{key}"), suffix, json!(value));
    }
}

/// The invariant context of one walk level: the flat-path prefix, the optional
/// depth reached, and the requested detail level.
struct WalkCtx<'a> {
    prefix: &'a str,
    opt_depth: usize,
    level: DetailLevel,
}

/// Walks every child group of a container, returning whether anything was
/// emitted and which child paths were included.
fn walk_children<'a>(
    node: &'a WebTemplateNode,
    groups: &[&'a WebTemplateNode],
    cx: &WalkCtx<'_>,
    out: &mut Map<String, Value>,
) -> (bool, Vec<&'a str>) {
    let mut emitted = false;
    let mut included: Vec<&str> = Vec::new();
    // Instances per container cardinality, so an optional child stops at the
    // upper bound.
    let mut card_counts = vec![0usize; node.cardinalities.len()];
    let mut emitted_paths: Vec<&str> = Vec::new();
    let (origins, members): (Vec<&&WebTemplateNode>, Vec<&&WebTemplateNode>) =
        groups.iter().partition(|c| history_origin_of(c).is_some());
    for child in members.into_iter().chain(origins) {
        // NOTE: RM `data_structures` §HISTORY `Events_valid`: a HISTORY holds an
        // event or a summary, so its in-context `origin` follows its content.
        if let Some(history) = history_origin_of(child)
            && !emitted_paths.iter().any(|p| p.starts_with(history))
        {
            continue;
        }
        // An attribute the RM does not declare (`ELEMENT.null_flavor` in the OPT 1.4
        // corpus) is not materialised.
        if !rm_declares(&child.aql_path) {
            continue;
        }
        let child_opt = cx.opt_depth + usize::from(is_optional(child));
        let include = match cx.level {
            DetailLevel::Required => child_opt == 0,
            DetailLevel::Medium | DetailLevel::Complete => true,
        };
        if !include || skips_optional(child, cx.level) {
            continue;
        }
        let ci = cardinality_index(node, child);
        if is_optional(child) && cardinality_full(node, ci, &card_counts) {
            continue;
        }
        included.push(child.aql_path.as_str());
        if walk_child(node, child, cx, &mut card_counts, out) {
            emitted = true;
            emitted_paths.push(child.aql_path.as_str());
        }
    }
    (emitted, included)
}

/// The `<history>/` prefix of an in-context HISTORY `origin` leaf, else `None`.
fn history_origin_of(child: &WebTemplateNode) -> Option<&str> {
    if child.in_context != Some(true) || child.id != "history_origin" {
        return None;
    }
    child
        .aql_path
        .strip_suffix("origin")
        .filter(|history| history.ends_with('/'))
}

/// Whether an optional child is left out: one with no conforming instance
/// form, or a coded name with no code, except at `complete`.
fn skips_optional(child: &WebTemplateNode, level: DetailLevel) -> bool {
    let uncoded_name = level != DetailLevel::Complete
        && child.name_rm_type.as_deref() == Some("DV_CODED_TEXT")
        && child.name_coded.is_none();
    is_optional(child)
        && (child.name_coded.as_ref().is_some_and(|cn| cn.incoherent)
            || uncoded_name
            || is_unsatisfiable_leaf(child))
}

/// The index of the bounded container cardinality a child sits under, if any.
fn cardinality_index(node: &WebTemplateNode, child: &WebTemplateNode) -> Option<usize> {
    node.cardinalities
        .iter()
        .position(|c| c.max != -1 && child.aql_path.starts_with(c.path.as_str()))
}

/// Whether the container cardinality at `index` has reached its upper bound.
fn cardinality_full(node: &WebTemplateNode, index: Option<usize>, counts: &[usize]) -> bool {
    index.is_some_and(|i| {
        let max = node
            .cardinalities
            .get(i)
            .map_or(usize::MAX, |c| usize::try_from(c.max).unwrap_or(usize::MAX));
        counts.get(i).is_some_and(|&n| n >= max)
    })
}

/// Walks one included child, materialising a second occurrence at the
/// `Complete` level to demonstrate repetition (cardinality permitting).
fn walk_child(
    node: &WebTemplateNode,
    child: &WebTemplateNode,
    cx: &WalkCtx<'_>,
    card_counts: &mut [usize],
    out: &mut Map<String, Value>,
) -> bool {
    let ci = cardinality_index(node, child);
    let child_opt = cx.opt_depth + usize::from(is_optional(child));
    let child_prefix = format!("{}/{}", cx.prefix, child.flat_segment());
    // A mandatory child must materialise even when all of *its* children are
    // optional (else the mandatory node would go missing).
    let child_force = !is_optional(child);
    let source = interval::part_source(node, child);
    let mut emitted = interval::emit_shared_limit(node, child, &child_prefix, out)
        || walk(source, &child_prefix, child_opt, cx.level, child_force, out);
    if emitted && let Some(slot) = ci.and_then(|i| card_counts.get_mut(i)) {
        *slot += 1;
    }
    if cx.level == DetailLevel::Complete
        && emitted
        && child.is_repeating()
        && !cardinality_full(node, ci, card_counts)
    {
        let second_prefix = format!("{}/{}:1", cx.prefix, child.id);
        let second_emitted = walk(child, &second_prefix, child_opt, cx.level, false, out);
        emitted |= second_emitted;
        if second_emitted && let Some(slot) = ci.and_then(|i| card_counts.get_mut(i)) {
            *slot += 1;
        }
    }
    emitted
}

/// Materialises the children a `min >= 1` container cardinality requires.
fn satisfy_cardinalities<'a>(
    node: &WebTemplateNode,
    groups: &[&'a WebTemplateNode],
    included: &mut Vec<&'a str>,
    cx: &WalkCtx<'_>,
    out: &mut Map<String, Value>,
) -> bool {
    let mut emitted = false;
    for card in &node.cardinalities {
        let min = card.min.and_then(|m| usize::try_from(m).ok()).unwrap_or(0);
        let mut count = included
            .iter()
            .filter(|p| p.starts_with(card.path.as_str()))
            .count();
        for child in groups.iter().filter(|c| c.aql_path.starts_with(&card.path)) {
            if count >= min {
                break;
            }
            if included.contains(&child.aql_path.as_str()) {
                continue;
            }
            let child_prefix = format!("{}/{}", cx.prefix, child.flat_segment());
            included.push(child.aql_path.as_str());
            emitted |= walk(child, &child_prefix, cx.opt_depth, cx.level, true, out);
            count += 1;
        }
    }
    emitted
}

/// Materialises a child under each mandatory attribute (AOM 1.4
/// `master04-constraint_model_package.adoc` §existence) where one is reachable.
fn satisfy_existence<'a>(
    node: &WebTemplateNode,
    groups: &[&'a WebTemplateNode],
    included: &mut Vec<&'a str>,
    cx: &WalkCtx<'_>,
    out: &mut Map<String, Value>,
) -> bool {
    let mut emitted = false;
    for ex in &node.existence {
        if ex.min < 1 || included.iter().any(|p| under_attribute(p, &ex.path)) {
            continue;
        }
        if let Some(child) = groups.iter().find(|c| {
            under_attribute(&c.aql_path, &ex.path)
                && rm_declares(&c.aql_path)
                && !skips_optional(c, cx.level)
        }) {
            let child_prefix = format!("{}/{}", cx.prefix, child.flat_segment());
            included.push(child.aql_path.as_str());
            emitted |= walk(child, &child_prefix, cx.opt_depth, cx.level, true, out);
        }
    }
    emitted
}

/// Whether `path` lies under the attribute at `attribute_path`: the attribute
/// itself, or a node or attribute beneath it.
fn under_attribute(path: &str, attribute_path: &str) -> bool {
    path.strip_prefix(attribute_path)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['[', '/']))
}

/// The RM attribute an `aql_path` ends in, its predicate stripped.
fn tail_attribute(aql_path: &str) -> &str {
    let tail = aql_path.rsplit('/').next().unwrap_or(aql_path);
    tail.split('[').next().unwrap_or(tail)
}

/// Whether a `value` child of `groups` emitted a flat entry under `prefix`.
fn value_emitted(groups: &[&WebTemplateNode], prefix: &str, out: &Map<String, Value>) -> bool {
    groups.iter().any(|c| {
        if tail_attribute(&c.aql_path) != "value" {
            return false;
        }
        party::emitted_under(&format!("{prefix}/{}", c.flat_segment()), out)
    })
}

/// Emits the `null_flavour` of a value-less ELEMENT, the one shape in which RM
/// `data_structures` §ELEMENT `Inv_null_flavour_indicated` requires it.
fn walk_null_flavour(
    null_constraints: &[WebTemplateNode],
    cx: &WalkCtx<'_>,
    out: &mut Map<String, Value>,
) -> bool {
    null_constraints
        .iter()
        .find(|c| c.id == "_null_flavour")
        .is_some_and(|child| {
            let child_prefix = format!("{}/{}", cx.prefix, child.flat_segment());
            walk(child, &child_prefix, cx.opt_depth, cx.level, true, out)
        })
}

/// One mandatory structural attribute to fill: the owners its path reaches,
/// the stub that names the attribute, and the empty node that fills it.
struct MandatoryFill<'a> {
    owner: Vec<PathSegment>,
    stub: &'a WebTemplateStructuralStub,
    filler: Obj,
}

/// Every mandatory structural attribute of `tree` with a stub, and the empty
/// node its stub constrains (AOM 1.4 §existence, §`Valid_value`).
///
/// # Errors
/// [`FlatError::Rm`] should a stub not build.
fn mandatory_fills(tree: &WebTemplateNode) -> Result<Vec<MandatoryFill<'_>>, FlatError> {
    let mut mandatory: BTreeSet<&str> = BTreeSet::new();
    let mut stubs: BTreeMap<&str, &WebTemplateStructuralStub> = BTreeMap::new();
    collect_mandatory_structures(tree, &mut mandatory, &mut stubs);
    let mut fills = Vec::new();
    for path in mandatory {
        let Some(stub) = stubs.get(path).copied() else {
            continue;
        };
        let Some(owner) = path
            .strip_suffix(stub.attr.as_str())
            .and_then(|p| p.strip_suffix('/'))
        else {
            continue;
        };
        let owner = if owner.is_empty() {
            Vec::new()
        } else {
            match owner.parse::<RmPath>() {
                Ok(p) => p.segments,
                // NOTE: no openEHR spec governs example generation — an owner
                // path that does not parse locates nothing, so nothing is filled.
                Err(_) => continue,
            }
        };
        let default_name = if stub.rm_type == "HISTORY" {
            "History"
        } else {
            "Tree"
        };
        let filler = structural_from(stub, default_name)?;
        fills.push(MandatoryFill {
            owner,
            stub,
            filler,
        });
    }
    Ok(fills)
}

/// Fills each absent mandatory structural attribute of the canonical value
/// `root` with the empty node its stub constrains.
fn fill_mandatory_structures(root: &mut Value, tree: &WebTemplateNode) -> Result<(), FlatError> {
    for fill in mandatory_fills(tree)? {
        let filler = typed::render(&*fill.filler);
        for_each_at_mut(root, &fill.owner, &mut |obj| {
            if let Value::Object(m) = obj
                && !m.contains_key(&fill.stub.attr)
            {
                m.insert(fill.stub.attr.clone(), filler.clone());
            }
        });
    }
    Ok(())
}

/// Adds the occurrences a content-less mandatory SECTION is short of, up to
/// its lower bound (`SECTION.items` is optional).
fn fill_content_less_sections(
    composition: &mut dyn RmObject,
    node: &WebTemplateNode,
    rm_version: &str,
) -> Result<(), FlatError> {
    for child in &node.children {
        if child.rm_type == "SECTION" && child.children.is_empty() {
            insert_missing_occurrences(composition, child, rm_version)?;
        }
        fill_content_less_sections(composition, child, rm_version)?;
    }
    Ok(())
}

/// Inserts empty instances of `node` under every owner its `aql_path` reaches
/// until each holds the node's occurrences lower bound.
fn insert_missing_occurrences(
    composition: &mut dyn RmObject,
    node: &WebTemplateNode,
    rm_version: &str,
) -> Result<(), FlatError> {
    let Some(min) = node
        .min
        .and_then(|m| usize::try_from(m).ok())
        .filter(|m| *m >= 1)
    else {
        return Ok(());
    };
    // NOTE: no openEHR spec governs example generation — a path that does not
    // parse locates nothing, so nothing is inserted.
    let Ok(path) = node.aql_path.parse::<RmPath>() else {
        return Ok(());
    };
    let Some((last, owner)) = path.segments.split_last() else {
        return Ok(());
    };
    let name = last
        .predicate
        .name_value
        .clone()
        .or_else(|| node.localized_name.clone())
        .or_else(|| node.name.clone())
        .unwrap_or_else(|| node.id.clone());
    let mut instance = typed::make(&node.rm_type, [("name", typed::o(typed::dv_text(&name)?))])?;
    if let Some(id) = recorded_archetype_id(node) {
        instance.put("archetype_node_id", typed::s(id))?;
    }
    stamp_archetype_details(&mut *instance, node, false, "", rm_version)?;
    for_each_in_tree(composition, owner, &mut |obj| {
        let Some(items) = obj.items(&last.attribute) else {
            return Ok(());
        };
        let present = items
            .filter(|item| matches(&last.predicate, typed::view(*item)))
            .count();
        for _ in present..min {
            obj.push_obj(&last.attribute, instance.clone_box())?;
        }
        Ok(())
    })
}

/// Applies `f` to every object `segments` reach from `node` in a built tree,
/// as [`for_each_at_mut`] does over a canonical value.
fn for_each_in_tree(
    node: &mut dyn RmObject,
    segments: &[PathSegment],
    f: &mut dyn FnMut(&mut dyn RmObject) -> Result<(), FlatError>,
) -> Result<(), FlatError> {
    let Some((segment, rest)) = segments.split_first() else {
        return f(node);
    };
    if let Some(items) = node.items_mut(&segment.attribute) {
        for item in items {
            if matches(&segment.predicate, typed::view(&*item)) {
                for_each_in_tree(item, rest, f)?;
            }
        }
        return Ok(());
    }
    if let Some(child) = node.object_mut(&segment.attribute)
        && matches(&segment.predicate, typed::view(&*child))
    {
        for_each_in_tree(child, rest, f)?;
    }
    Ok(())
}

/// Collects the mandatory attribute paths and the structural stubs of the
/// whole web-template tree.
fn collect_mandatory_structures<'a>(
    node: &'a WebTemplateNode,
    mandatory: &mut BTreeSet<&'a str>,
    stubs: &mut BTreeMap<&'a str, &'a WebTemplateStructuralStub>,
) {
    for ex in node.existence.iter().filter(|ex| ex.min >= 1) {
        mandatory.insert(ex.path.as_str());
    }
    for stub in &node.structural_stubs {
        stubs.entry(stub.path.as_str()).or_insert(stub);
    }
    for child in &node.children {
        collect_mandatory_structures(child, mandatory, stubs);
    }
}

/// Applies `f` to every node `segments` reach from `node` (BASE
/// `master11-paths` §"Predicate Expressions").
fn for_each_at_mut(node: &mut Value, segments: &[PathSegment], f: &mut dyn FnMut(&mut Value)) {
    let Some((segment, rest)) = segments.split_first() else {
        f(node);
        return;
    };
    let Some(child) = node.get_mut(&segment.attribute) else {
        return;
    };
    match child {
        Value::Array(items) => {
            for item in items {
                if segment.predicate.matches(item) {
                    for_each_at_mut(item, rest, f);
                }
            }
        }
        single => {
            if segment.predicate.matches(single) {
                for_each_at_mut(single, rest, f);
            }
        }
    }
}

/// The children to consider under a container, one per `aql_path`; under an
/// `EVENT_CONTEXT`, only `other_context` (master06).
fn child_groups(node: &WebTemplateNode) -> Vec<&WebTemplateNode> {
    let mut seen: HashSet<&str> = HashSet::new();
    let context = node.rm_type == "EVENT_CONTEXT";
    node.children
        .iter()
        .filter(|c| !context || c.aql_path.contains("/other_context"))
        .filter(|c| seen.insert(c.aql_path.as_str()))
        .collect()
}

/// Whether a node is optional (occurrences lower bound `< 1`).
fn is_optional(node: &WebTemplateNode) -> bool {
    node.min.unwrap_or(0) < 1
}

/// Whether some RM class declares the attribute `aql_path` ends in, by name,
/// since a template child may sit several RM levels down.
fn rm_declares(aql_path: &str) -> bool {
    static DECLARED: std::sync::LazyLock<BTreeSet<&str>> = std::sync::LazyLock::new(|| {
        openehr_rm::v1_2::model::classes()
            .flat_map(|c| c.attributes.iter().map(|a| a.name))
            .collect()
    });
    let attr = tail_attribute(aql_path);
    attr.is_empty() || DECLARED.contains(attr)
}

// ── leaf value emission ─────────────────────────────────────────────────────────

/// Emit the flat `path|suffix` entries for one leaf value at `base`. Returns
/// whether anything was emitted.
fn emit_leaf(node: &WebTemplateNode, base: &str, out: &mut Map<String, Value>) -> bool {
    let rm = node.rm_type.split('<').next().unwrap_or(&node.rm_type);
    match rm {
        "DV_TEXT" | "DV_PARAGRAPH" => {
            put(out, base, "", json!(example_text(node)));
        }
        "DV_URI" => {
            // A C_STRING pattern or value list first, so the leaf satisfies
            // `C_STRING.valid_value`.
            let value = first_input(node)
                .and_then(|i| i.validation.as_ref())
                .and_then(|v| v.pattern.as_deref())
                .and_then(example_for_pattern)
                .or_else(|| list_value(first_input(node)))
                .unwrap_or_else(|| "http://example.org/resource".to_owned());
            put(out, base, "", json!(value));
        }
        "DV_EHR_URI" => {
            // A DV_EHR_URI value MUST have scheme `ehr` (RM data_types
            // `UML/classes/org.openehr.rm.data_types.dv_ehr_uri.adoc`
            // §`Scheme_valid`: `scheme.is_equal(Ehr_scheme)`); this is
            // non-negotiable, so the value is always a valid `ehr:` URI even when a
            // C_STRING pattern also constrains it — an ehr URI that also matches the
            // pattern when one exists ([`ehr_uri_example`]), else the default. (A
            // pattern no ehr URI can match is a defective OPT constraint; the
            // OPTIONAL leaf carrying it is omitted upstream in [`walk`].)
            put(out, base, "", json!(ehr_uri_example(node)));
        }
        "DV_CODED_TEXT" => emit_coded_text(node, base, out),
        "CODE_PHRASE" => emit_code_phrase(node, base, out),
        "DV_QUANTITY" => emit_quantity(node, base, out),
        "DV_COUNT" => {
            let range = first_input(node).and_then(input_range);
            put(out, base, "", json!(pick_count(range)));
        }
        "DV_PROPORTION" => emit_proportion(node, base, out),
        "DV_ORDINAL" => emit_ordinal(node, base, out, false),
        "DV_SCALE" => emit_ordinal(node, base, out, true),
        "DV_BOOLEAN" => put(out, base, "", json!(example_boolean(node))),
        "DV_DATE_TIME" | "DV_DATE" | "DV_TIME" => {
            put(out, base, "", json!(temporal::example_temporal(node, rm)));
        }
        "DV_DURATION" => put(out, base, "", json!(example_duration(node))),
        "DV_IDENTIFIER" => {
            // `id` is RM-mandatory (RM `data_types` §`DV_IDENTIFIER`); honour a
            // C_STRING constraint on it, else a placeholder.
            let id = input_with_suffix(node, "id")
                .and_then(constrained_string_example)
                .unwrap_or_else(|| "example-id".to_owned());
            put(out, base, "id", json!(id));
            // Fill any OPT-constrained (hence, per the builder, mandated)
            // sub-attribute with a conforming value so the example validates
            // (AOM 1.4 `C_STRING.valid_value`; the validator enforces a
            // constrained-and-mandatory DV_IDENTIFIER sub-attribute's presence).
            for part in ["issuer", "assigner", "type"] {
                if let Some(value) =
                    input_with_suffix(node, part).and_then(constrained_string_example)
                {
                    put(out, base, part, json!(value));
                }
            }
        }
        "DV_MULTIMEDIA" => {
            put(out, base, "", json!("http://example.org/media"));
            // Honour a `C_CODE_PHRASE` list on `media_type` (captured in
            // `code_lists` — the constraint the validator enforces).
            let media = node
                .code_lists
                .iter()
                .find(|cl| cl.attr == "media_type")
                .and_then(|cl| cl.codes.first())
                .map_or("text/plain", String::as_str);
            put(out, base, "mediatype", json!(media));
            // A plausible non-zero size. `Size_valid` is `size >= 0`
            // (`RM docs/UML/classes/org.openehr.rm.data_types.dv_multimedia.adoc`
            // §Invariants), so 0 is spec-valid — but a referenced resource of
            // zero bytes is unreal, and these are illustrative examples.
            put(out, base, "size", json!(1024));
        }
        "DV_PARSABLE" => {
            // master05 §DV_PARSABLE: bare `value` + `|formalism`. The formalism is
            // an RM-mandatory String the archetype usually constrains to a closed
            // C_STRING list (e.g. `text/html`); pick its first member so the
            // example is valid — never the bare `"text"` default when a list
            // constrains it (AOM 1.4 `C_STRING.valid_value`).
            let value = input_with_suffix(node, "value")
                .or_else(|| first_input(node))
                .and_then(|i| i.validation.as_ref())
                .and_then(|v| v.pattern.as_deref())
                .and_then(example_for_pattern)
                .unwrap_or_else(|| "example".to_owned());
            let formalism = input_with_suffix(node, "formalism")
                .filter(|i| i.list_open != Some(true))
                .and_then(|i| i.list.first())
                .map_or_else(|| "text".to_owned(), |cv| cv.value.clone());
            put(out, base, "", json!(value));
            put(out, base, "formalism", json!(formalism));
        }
        // A slot NARROWED to a concrete non-default party subtype must
        // materialize: the builder's unset-subject default is PARTY_SELF
        // (master05 §OBSERVATION `/subject` row Note), which the template's own
        // constraint then refuses — so the example emits the minimal members
        // the narrowed subtype mandates. PARTY_RELATED additionally carries
        // `relationship` 1..1 (RM common `party_related.adoc`), whose example
        // code comes from the node's own relationship child.
        "PARTY_IDENTIFIED" => put(out, base, "name", json!("Example party")),
        "PARTY_RELATED" => {
            put(out, base, "name", json!("Example party"));
            let rel_base = format!("{base}/relationship");
            if let Some(rel) = node
                .children
                .iter()
                .find(|c| c.id == "relationship" || c.aql_path.ends_with("/relationship"))
            {
                emit_coded_text(rel, &rel_base, out);
            } else {
                // Unconstrained: the openEHR `related party relationship`
                // group's canonical unknown (TERM 3.1.0).
                put(out, &rel_base, "code", json!("253"));
                put(out, &rel_base, "value", json!("unknown"));
                put(out, &rel_base, "terminology", json!("openehr"));
            }
        }
        // Every OTHER party leaf (an unnarrowed PARTY_PROXY, PARTY_SELF) is
        // skipped rather than fabricated: an unset `ENTRY.subject` defaults
        // to PARTY_SELF and a `COMPOSITION.composer` comes from
        // `ctx/composer_*`, so inventing a named party here would put a
        // fictitious person in the example. See the module NOTE. A DV_STATE
        // is left out too: master05 has no §DV_STATE table to spell it (#3936).
        _ => return false,
    }
    true
}

/// Insert a flat entry at `base` (bare) or `base|suffix`.
fn put(out: &mut Map<String, Value>, base: &str, suffix: &str, value: Value) {
    let key = if suffix.is_empty() {
        base.to_owned()
    } else {
        format!("{base}|{suffix}")
    };
    out.insert(key, value);
}

/// A deterministic text value: the first enumerated value (a non-open string
/// list), else the node's rubric name, else a generic placeholder.
fn example_text(node: &WebTemplateNode) -> String {
    if let Some(input) = first_input(node)
        && input.input_type == WebTemplateInputType::Text
        && input.list_open != Some(true)
        && let Some(cv) = input.list.first()
    {
        return cv.value.clone();
    }
    // Honour a C_STRING value pattern when one constrains the free text
    // (AOM 1.4 `C_STRING.valid_value`).
    if let Some(value) = first_input(node)
        .and_then(|i| i.validation.as_ref())
        .and_then(|v| v.pattern.as_deref())
        .and_then(example_for_pattern)
    {
        return value;
    }
    node.name
        .clone()
        .unwrap_or_else(|| "Example text".to_owned())
}

/// A deterministic string satisfying a leaf's `C_STRING` value pattern, for the
/// literal-ish patterns the corpus carries (`/abcdef/`, `/xyz/`). Returns `None`
/// when the pattern uses regex metacharacters (no single canonical instance) —
/// the caller then falls back to its type default. AOM 1.4 `C_STRING.valid_value`
/// (`AM/docs/AOM1.4/master04-constraint_model_package.adoc` §`C_STRING`): a value
/// is valid iff it matches the pattern; the ADL regex is `/`-delimited
/// (`ADL1.4/master05-cadl.adoc` §Regular Expression).
fn example_for_pattern(pattern: &str) -> Option<String> {
    const META: &[char] = &[
        '.', '^', '$', '*', '+', '?', '(', ')', '[', ']', '{', '}', '|', '\\',
    ];
    let body = pattern
        .strip_prefix('/')
        .and_then(|p| p.strip_suffix('/'))
        .unwrap_or(pattern);
    // A metacharacter escaped with a backslash stands for itself: `a\.b` names `a.b`.
    let mut literal = String::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => literal.push(chars.next().filter(|n| META.contains(n))?),
            c if META.contains(&c) => return None,
            c => literal.push(c),
        }
    }
    if literal.is_empty() {
        return None;
    }
    // A literal pattern matches its own text; confirm before committing to it.
    pattern_matches(body, &literal).then_some(literal)
}

/// A deterministic value satisfying a leaf sub-attribute's `C_STRING` constraint
/// (a closed value list or a value pattern), or `None` when the input carries no
/// enforceable string constraint. Used to fill an OPT-constrained (hence
/// mandated) `DV_IDENTIFIER` sub-attribute (AOM 1.4
/// `master04-constraint_model_package.adoc` §`C_STRING`). For a pattern, the
/// literal pattern body is offered when it satisfies its own regex (e.g. `gov.si`,
/// where `.` matches the literal dot) — a conforming instance even when the
/// pattern carries regex metacharacters that [`example_for_pattern`] declines.
fn constrained_string_example(input: &WebTemplateInput) -> Option<String> {
    if input.list_open != Some(true)
        && let Some(cv) = input.list.first()
    {
        return Some(cv.value.clone());
    }
    let pattern = input.validation.as_ref()?.pattern.as_deref()?;
    example_for_pattern(pattern).or_else(|| {
        let body = pattern
            .strip_prefix('/')
            .and_then(|p| p.strip_suffix('/'))
            .unwrap_or(pattern);
        (!body.is_empty() && pattern_matches(pattern, body)).then(|| body.to_owned())
    })
}

/// Whether `value` satisfies an ADL `C_STRING` regex `pattern` (`/`-delimited,
/// anchored full-match — mirroring the leaf validator's `matches_pattern`). An
/// uninterpretable pattern is treated as matching (it cannot be evaluated, so it
/// does not over-constrain the example).
fn pattern_matches(pattern: &str, value: &str) -> bool {
    let body = pattern
        .strip_prefix('/')
        .and_then(|p| p.strip_suffix('/'))
        .unwrap_or(pattern);
    match regex::Regex::new(&format!("^(?:{body})$")) {
        Ok(re) => re.is_match(value),
        Err(_) => true,
    }
}

/// The C_STRING value pattern constraining a leaf, if any.
fn value_pattern(node: &WebTemplateNode) -> Option<&str> {
    node.inputs
        .first()
        .and_then(|i| i.validation.as_ref())
        .and_then(|v| v.pattern.as_deref())
}

/// The default DV_EHR_URI value — scheme `ehr` (RM `DV_EHR_URI.Scheme_valid`).
const EHR_URI_DEFAULT: &str = "ehr://example.org/composition";

/// A deterministic DV_EHR_URI value: always an `ehr:`-scheme URI (RM data_types
/// `UML/classes/org.openehr.rm.data_types.dv_ehr_uri.adoc` §`Scheme_valid`), and
/// matching the leaf's C_STRING pattern when the default (or a literal instance
/// that is itself an ehr URI) satisfies it. When no ehr URI can satisfy the
/// pattern the default is returned — a valid RM value; the un-committable OPTIONAL
/// leaf carrying such a defective OPT constraint is omitted in [`walk`].
fn ehr_uri_example(node: &WebTemplateNode) -> String {
    let Some(pattern) = value_pattern(node) else {
        return EHR_URI_DEFAULT.to_owned();
    };
    if pattern_matches(pattern, EHR_URI_DEFAULT) {
        return EHR_URI_DEFAULT.to_owned();
    }
    // A literal pattern instance that is itself an `ehr:` URI satisfies both.
    match example_for_pattern(pattern) {
        Some(lit) if lit.starts_with("ehr:") => lit,
        _ => EHR_URI_DEFAULT.to_owned(),
    }
}

/// Whether an OPTIONAL leaf has no committable value because its archetype
/// C_STRING constraint contradicts an RM invariant of the leaf type — currently a
/// DV_EHR_URI whose value pattern no `ehr:`-scheme URI can match (the OPT's
/// C_STRING contradicts RM `DV_EHR_URI.Scheme_valid`). Such a leaf is omitted from
/// the example when optional (the example must be committable — the same posture
/// as an incoherent coded-name node), never fabricated into an invalid value.
fn is_unsatisfiable_leaf(node: &WebTemplateNode) -> bool {
    let rm = node.rm_type.split('<').next().unwrap_or(&node.rm_type);
    if rm != "DV_EHR_URI" {
        return false;
    }
    value_pattern(node).is_some_and(|p| !pattern_matches(p, &ehr_uri_example(node)))
}

fn emit_coded_text(node: &WebTemplateNode, base: &str, out: &mut Map<String, Value>) {
    let input = input_with_suffix(node, "code").or_else(|| first_input(node));
    let (code, value, terminology) = coded_example(input);
    put(out, base, "code", json!(code));
    put(out, base, "value", json!(value));
    put(out, base, "terminology", json!(terminology));
}

fn emit_code_phrase(node: &WebTemplateNode, base: &str, out: &mut Map<String, Value>) {
    let input = input_with_suffix(node, "code").or_else(|| first_input(node));
    let (code, _value, terminology) = coded_example(input);
    put(out, base, "code", json!(code));
    put(out, base, "terminology", json!(terminology));
}

/// The `(code, value, terminology)` for an example coded value: the first entry
/// of the input's coded list, else a placeholder local code. The list labels
/// already carry the display text — term definitions, then the TERM 3.1.0
/// rubric for `openehr` codes (`webtemplate::inputs::coded_value`).
fn coded_example(input: Option<&WebTemplateInput>) -> (String, String, String) {
    match input {
        Some(i) if !i.list.is_empty() => {
            let Some(cv) = i.list.first() else {
                return (String::new(), String::new(), "local".to_owned());
            };
            let terminology = i.terminology.clone().unwrap_or_else(|| "local".to_owned());
            let value = cv.label.clone().unwrap_or_else(|| cv.value.clone());
            (cv.value.clone(), value, terminology)
        }
        Some(i) => (
            "at0000".to_owned(),
            "Example".to_owned(),
            i.terminology.clone().unwrap_or_else(|| "local".to_owned()),
        ),
        None => (
            "at0000".to_owned(),
            "Example".to_owned(),
            "local".to_owned(),
        ),
    }
}

fn emit_quantity(node: &WebTemplateNode, base: &str, out: &mut Map<String, Value>) {
    let unit_input = input_with_suffix(node, "unit");
    let unit = unit_input
        .and_then(|i| i.list.first())
        .map(|cv| cv.value.clone())
        .or_else(|| {
            // No enumerated C_QUANTITY_ITEM unit list: if the constraint fixes a
            // measurement `property`, emit a valid unit for it (the primary/base
            // unit, else the first) so the generated example satisfies the
            // property→units check (openEHR `PropertyUnitData.xml` table). A
            // property with no table entry falls through to the "1" default.
            node.quantity_property.as_deref().and_then(|p| {
                let units = openehr_term::bundle::openehr().units_for_property(p);
                units
                    .iter()
                    .find(|u| u.primary)
                    .or_else(|| units.first())
                    .map(|u| u.text.clone())
            })
        })
        .unwrap_or_else(|| "1".to_owned());
    // Prefer the magnitude input's own range, else the range scoped to the unit.
    let range = input_with_suffix(node, "magnitude")
        .and_then(input_range)
        .or_else(|| {
            unit_input
                .and_then(|i| i.list.first())
                .and_then(|cv| cv.validation.as_ref())
                .and_then(|v| v.range.as_ref())
        });
    put(out, base, "magnitude", json!(pick_decimal(range)));
    put(out, base, "units", json!(unit));
}

fn emit_proportion(node: &WebTemplateNode, base: &str, out: &mut Map<String, Value>) {
    // Choose values satisfying the DV_PROPORTION invariants for the first
    // allowed kind AND the archetype's numerator/denominator ranges (RM
    // data_types `dv_proportion.adoc`: `Unitary_validity` denominator = 1,
    // `Percent_validity` 100, `Fraction_validity` integral, `Valid_denominator`
    // ≠ 0). `type` codes (PROPORTION_KIND): ratio 0, unitary 1, percent 2,
    // fraction 3, integer_fraction 4. The ranges ride on the
    // `numerator`/`denominator` inputs (master05 §DV_PROPORTION), which the leaf
    // validator range-checks, so the picked values must land inside them.
    let type_code = match node.proportion_types.first().map(String::as_str) {
        Some("unitary") => 1,
        Some("percent") => 2,
        Some("fraction") => 3,
        Some("integer_fraction") => 4,
        _ => 0,
    };
    let num_input = input_with_suffix(node, "numerator");
    let den_input = input_with_suffix(node, "denominator");
    // Fraction kinds force integral numerator+denominator; the builder also types
    // the numerator/denominator inputs as `Integer` when the archetype constrains
    // `is_integral` (RM `Is_integral_validity`).
    let integral = matches!(type_code, 3 | 4)
        || num_input.is_some_and(|i| i.input_type == WebTemplateInputType::Integer)
        || den_input.is_some_and(|i| i.input_type == WebTemplateInputType::Integer);
    let numerator = pick_proportion_part(num_input.and_then(input_range), integral, false);
    let denominator = match type_code {
        1 => 1.0,   // Unitary_validity: denominator = 1
        2 => 100.0, // Percent_validity: denominator = 100
        _ => pick_proportion_part(den_input.and_then(input_range), integral, true),
    };
    put(out, base, "numerator", json!(numerator));
    put(out, base, "denominator", json!(denominator));
    put(out, base, "type", json!(type_code));
}

/// Pick a DV_PROPORTION numerator/denominator inside `range` (deterministic).
/// `integral` forces a whole number (fraction kinds / `is_integral`), `avoid_zero`
/// forbids `0` (a denominator must be non-zero — `Valid_denominator`). Falls back
/// to the nearest in-range decimal when no in-range integer exists (a contradictory
/// integral range — none in the corpus).
fn pick_proportion_part(range: Option<&WebTemplateRange>, integral: bool, avoid_zero: bool) -> f64 {
    let v = pick_decimal(range);
    if !integral {
        return v;
    }
    for cand in [v.round(), v.floor(), v.ceil()] {
        if in_decimal_range(cand, range) && !(avoid_zero && cand == 0.0) {
            return cand;
        }
    }
    v
}

/// Whether `v` satisfies a `WebTemplateRange` (honouring `minOp`/`maxOp`; missing
/// bounds are unbounded) — mirrors the leaf validator's `in_range`.
fn in_decimal_range(v: f64, range: Option<&WebTemplateRange>) -> bool {
    let Some(r) = range else { return true };
    if let Some(min) = r.min.as_ref().and_then(Value::as_f64) {
        let ok = if r.min_op.as_deref() == Some(">") {
            v > min
        } else {
            v >= min
        };
        if !ok {
            return false;
        }
    }
    if let Some(max) = r.max.as_ref().and_then(Value::as_f64) {
        let ok = if r.max_op.as_deref() == Some("<") {
            v < max
        } else {
            v <= max
        };
        if !ok {
            return false;
        }
    }
    true
}

fn emit_ordinal(node: &WebTemplateNode, base: &str, out: &mut Map<String, Value>, scale: bool) {
    let numeric_suffix = if scale { "scale" } else { "ordinal" };
    if let Some(cv) = first_input(node).and_then(|i| i.list.first()) {
        let numeric = if scale {
            json!(cv.scale.unwrap_or(0.0))
        } else {
            json!(cv.ordinal.unwrap_or(0))
        };
        put(out, base, numeric_suffix, numeric);
        put(out, base, "code", json!(cv.value));
        put(
            out,
            base,
            "value",
            json!(cv.label.clone().unwrap_or_else(|| cv.value.clone())),
        );
    } else {
        put(
            out,
            base,
            numeric_suffix,
            if scale { json!(0.0) } else { json!(0) },
        );
        put(out, base, "code", json!("at0000"));
        put(out, base, "value", json!("Example"));
    }
}

/// A deterministic duration example honouring the `C_DURATION` allowed-fields
/// pattern (encoded by the builder as which per-field inputs exist — mirroring
/// the validator) and the ISO duration range: the range minimum when one is
/// declared, else one unit of the first allowed field, else `PT1H`.
fn example_duration(node: &WebTemplateNode) -> String {
    // ISO-8601 duration fields, coarsest → finest, with the RM's nominal field
    // lengths in seconds (matching the leaf validator's `duration_seconds`, so a
    // picked value agrees with the range check byte-for-byte): year = 365.25 d,
    // month = 30.4375 d (RM data_types §DV_DURATION magnitude semantics).
    const ISO: &[(&str, bool, char, f64)] = &[
        ("year", false, 'Y', 31_557_600.0),
        ("month", false, 'M', 2_629_800.0),
        ("week", false, 'W', 604_800.0),
        ("day", false, 'D', 86_400.0),
        ("hour", true, 'H', 3_600.0),
        ("minute", true, 'M', 60.0),
        ("second", true, 'S', 1.0),
    ];
    let allowed: Vec<&str> = node
        .inputs
        .iter()
        .filter_map(|i| i.suffix.as_deref())
        .collect();
    // The fields the C_DURATION pattern permits (all when the node lists none or
    // the full seven), coarsest → finest.
    let usable: Vec<&(&str, bool, char, f64)> = ISO
        .iter()
        .filter(|f| allowed.is_empty() || allowed.len() >= 7 || allowed.contains(&f.0))
        .collect();
    // A whole count `n` of `field` (kept as f64 to avoid a lossy float→int cast;
    // printed with no fractional digits).
    let fmt = |field: &(&str, bool, char, f64), n: f64| -> String {
        let (_, is_time, letter, _) = *field;
        if is_time {
            format!("PT{n:.0}{letter}")
        } else {
            format!("P{n:.0}{letter}")
        }
    };
    // Unconstrained: one unit of the coarsest usable field (the historic default).
    let Some(range) = node.duration_range.as_ref() else {
        return usable
            .first()
            .map_or_else(|| EXAMPLE_DURATION.to_owned(), |field| fmt(field, 1.0));
    };
    // Ranged: express a whole count of the FINEST usable field (maximal
    // granularity) inside [min, max] honouring the AOM interval inclusivity
    // (`minOp`/`maxOp` `>`/`<` = excluded bound; BASE foundation_types Interval).
    let field = usable
        .last()
        .copied()
        .unwrap_or(&("hour", true, 'H', 3_600.0));
    let unit = field.3;
    let min_secs = range.min.as_ref().and_then(Value::as_str).map(iso_seconds);
    let max_secs = range.max.as_ref().and_then(Value::as_str).map(iso_seconds);
    let min_excl = range.min_op.as_deref() == Some(">");
    let max_excl = range.max_op.as_deref() == Some("<");
    // The whole-count bounds (in field units) satisfying the second bounds,
    // kept in f64 to avoid a lossy float→int cast.
    let n_lo = match min_secs {
        Some(m) if min_excl => (m / unit).floor() + 1.0,
        Some(m) => (m / unit).ceil(),
        None => 0.0,
    }
    .max(0.0);
    let n_hi = match max_secs {
        Some(m) if max_excl => (m / unit).ceil() - 1.0,
        Some(m) => (m / unit).floor(),
        None => f64::INFINITY,
    };
    if n_lo > n_hi {
        // Contradictory bounds for this field — no in-range whole count exists.
        // Best effort: the literal minimum bound (or one unit).
        return range
            .min
            .as_ref()
            .and_then(Value::as_str)
            .map_or_else(|| fmt(field, 1.0), str::to_owned);
    }
    // Target: the midpoint when bounded above, else just above the minimum.
    let target = match max_secs {
        Some(mx) => f64::midpoint(min_secs.unwrap_or(0.0), mx),
        None => min_secs.unwrap_or(0.0) + unit,
    };
    let n = (target / unit).round().max(n_lo).min(n_hi);
    fmt(field, n)
}

/// Total seconds of an ISO-8601 duration string, using the RM's nominal field
/// lengths (the same constants the leaf validator's `duration_seconds` uses, so a
/// picked example duration and the range check agree). A part that does not parse
/// contributes nothing (the RM-invariant pass owns well-formedness).
fn iso_seconds(value: &str) -> f64 {
    let rest = value.strip_prefix('-').unwrap_or(value);
    let Some(rest) = rest.strip_prefix('P') else {
        return 0.0;
    };
    let (date_part, time_part) = rest.split_once('T').unwrap_or((rest, ""));
    iso_part_seconds(date_part, false) + iso_part_seconds(time_part, true)
}

/// Total seconds of one half of an ISO-8601 duration string.
///
/// `in_time` selects the time-half reading of the ambiguous `M` designator
/// (minutes rather than months).
fn iso_part_seconds(part: &str, in_time: bool) -> f64 {
    let mut total = 0.0;
    let mut num = String::new();
    for ch in part.chars() {
        if ch.is_ascii_digit() || ch == '.' || ch == ',' {
            num.push(if ch == ',' { '.' } else { ch });
            continue;
        }
        let n: f64 = num.parse().unwrap_or(0.0);
        num.clear();
        total += n * iso_designator_seconds(ch, in_time);
    }
    total
}

/// The RM's nominal length in seconds of one ISO-8601 duration designator.
fn iso_designator_seconds(designator: char, in_time: bool) -> f64 {
    match (designator, in_time) {
        ('Y', false) => 31_557_600.0,
        ('M', false) => 2_629_800.0,
        ('W', false) => 604_800.0,
        ('D', false) => 86_400.0,
        ('H', true) => 3_600.0,
        ('M', true) => 60.0,
        ('S', true) => 1.0,
        _ => 0.0,
    }
}

/// A deterministic boolean example: `false` when the archetype allows only
/// `false`, else `true`.
fn example_boolean(node: &WebTemplateNode) -> bool {
    let only_false = first_input(node).is_some_and(|i| {
        i.list.iter().any(|c| c.value == "false") && !i.list.iter().any(|c| c.value == "true")
    });
    !only_false
}

// ── input helpers ───────────────────────────────────────────────────────────────

fn first_input(node: &WebTemplateNode) -> Option<&WebTemplateInput> {
    node.inputs.first()
}

fn input_with_suffix<'a>(node: &'a WebTemplateNode, suffix: &str) -> Option<&'a WebTemplateInput> {
    node.inputs
        .iter()
        .find(|i| i.suffix.as_deref() == Some(suffix))
}

/// The first enumerated value of a (non-open) text input, if any.
fn list_value(input: Option<&WebTemplateInput>) -> Option<String> {
    let input = input?;
    if input.list_open == Some(true) {
        return None;
    }
    input.list.first().map(|cv| cv.value.clone())
}

fn input_range(input: &WebTemplateInput) -> Option<&WebTemplateRange> {
    input.validation.as_ref().and_then(|v| v.range.as_ref())
}

// ── numeric picking (deterministic, range-clamped) ──────────────────────────────

/// A plausible, non-zero decimal example value within `range`.
///
/// An unconstrained magnitude gets a deterministic non-zero default
/// (`DEFAULT_DECIMAL`); a range-constrained one is placed at the range
/// **midpoint** when both bounds exist (honouring the open-bound `>`/`<`
/// operators), and clamped toward the single stated bound otherwise. The result
/// never lands on `0.0` when the range admits a non-zero value: a zero example
/// magnitude is clinically unreal and defeats the multiplicative payload jitter
/// the example skeletons feed. Deterministic (no randomness): the same range
/// always yields the same value. The FLAT/STRUCTURED formats have no versioned
/// openEHR spec of their own — this pick policy is our own design.
fn pick_decimal(range: Option<&WebTemplateRange>) -> f64 {
    /// The default when no numeric bound is stated (a plausible non-zero value).
    const DEFAULT_DECIMAL: f64 = 10.0;
    /// The step taken across an open (`>` / `<`) bound.
    const STEP: f64 = 1.0;

    let Some(r) = range else {
        return DEFAULT_DECIMAL;
    };
    // Effective bounds, moved just inside an open (`>` / `<`) constraint.
    let lo = r.min.as_ref().and_then(Value::as_f64).map(|min| {
        if r.min_op.as_deref() == Some(">") {
            min + STEP
        } else {
            min
        }
    });
    let hi = r.max.as_ref().and_then(Value::as_f64).map(|max| {
        if r.max_op.as_deref() == Some("<") {
            max - STEP
        } else {
            max
        }
    });
    match (lo, hi) {
        (Some(lo), Some(hi)) => {
            let mid = f64::midpoint(lo, hi);
            // A midpoint of 0.0 on a range symmetric about zero (e.g. [-5, 5])
            // would land on the forbidden zero even though a non-zero value is
            // in range — bias to the positive half instead.
            if mid == 0.0 && hi > 0.0 {
                hi / 2.0
            } else {
                mid
            }
        }
        // Only a lower bound: sit at the floor, or the default when that is not
        // above zero (so the pick stays non-zero and in range).
        (Some(lo), None) => lo.max(DEFAULT_DECIMAL),
        // Only an upper bound: sit at the ceiling, or the default when that is
        // not below zero; a non-positive ceiling admits only a value below it.
        (None, Some(hi)) => {
            let v = hi.min(DEFAULT_DECIMAL);
            if v == 0.0 { hi - STEP } else { v }
        }
        (None, None) => DEFAULT_DECIMAL,
    }
}

/// An integer example value clamped into `range` (defaulting to `0`).
fn pick_count(range: Option<&WebTemplateRange>) -> i64 {
    let Some(r) = range else { return 0 };
    let mut v: i64 = 0;
    if let Some(min) = r.min.as_ref().and_then(Value::as_i64) {
        let lo = if r.min_op.as_deref() == Some(">") {
            min + 1
        } else {
            min
        };
        if v < lo {
            v = lo;
        }
    }
    if let Some(max) = r.max.as_ref().and_then(Value::as_i64) {
        let hi = if r.max_op.as_deref() == Some("<") {
            max - 1
        } else {
            max
        };
        if v > hi {
            v = hi;
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flat::webtemplate::builder::build_web_template;

    fn web_template(opt_rel: &str) -> WebTemplate {
        let path = format!("{}/{opt_rel}", env!("CARGO_MANIFEST_DIR"));
        let xml = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        let opt = openehr_its::opt14::from_xml(&xml).expect("parse OPT");
        build_web_template(&opt).expect("build web template")
    }

    /// The Demo Vitals template (OBSERVATION with a history of events) vendored
    /// for the FLAT tests.
    fn demo_vitals() -> WebTemplate {
        web_template("tests/fixtures/better/Demo Vitals.opt")
    }

    fn leaf_count(comp: &Value) -> usize {
        // Count populated DATA_VALUE leaves as a coarse coverage metric.
        fn rec(v: &Value, n: &mut usize) {
            match v {
                Value::Object(m) => {
                    if m.get("_type")
                        .and_then(Value::as_str)
                        .is_some_and(|t| t.starts_with("DV_"))
                    {
                        *n += 1;
                    }
                    for val in m.values() {
                        rec(val, n);
                    }
                }
                Value::Array(a) => {
                    for e in a {
                        rec(e, n);
                    }
                }
                _ => {}
            }
        }
        let mut n = 0;
        rec(comp, &mut n);
        n
    }

    #[test]
    fn parses_detail_level() {
        assert_eq!(DetailLevel::from_query(None), Ok(DetailLevel::Required));
        assert_eq!(
            DetailLevel::from_query(Some("required")),
            Ok(DetailLevel::Required)
        );
        assert_eq!(
            DetailLevel::from_query(Some("medium")),
            Ok(DetailLevel::Medium)
        );
        assert_eq!(
            DetailLevel::from_query(Some("complete")),
            Ok(DetailLevel::Complete)
        );
        assert!(DetailLevel::from_query(Some("full")).is_err());
    }

    #[test]
    fn parses_example_type() {
        assert_eq!(ExampleType::from_query(None), Ok(ExampleType::Input));
        assert_eq!(
            ExampleType::from_query(Some("input")),
            Ok(ExampleType::Input)
        );
        assert_eq!(
            ExampleType::from_query(Some("output")),
            Ok(ExampleType::Output)
        );
        assert!(ExampleType::from_query(Some("bogus")).is_err());
    }

    // A present out-of-enum value is refused even when it is empty or a
    // whitespace-padded spelling of a token: the declared default applies
    // only to an ABSENT parameter (ITS-REST
    // parameters/query/example_detail_level.yaml, example_type.yaml — closed
    // enums), so no present value may silently become one.
    #[test]
    fn refuses_present_out_of_enum_values() {
        for bad in ["", " ", " required ", "REQUIRED", "required\n"] {
            assert!(
                DetailLevel::from_query(Some(bad)).is_err(),
                "detail_level {bad:?} must refuse"
            );
        }
        for bad in ["", " ", " input ", "INPUT", "output "] {
            assert!(
                ExampleType::from_query(Some(bad)).is_err(),
                "type {bad:?} must refuse"
            );
        }
    }

    #[test]
    fn is_deterministic() {
        let wt = demo_vitals();
        let a = example_composition(&wt, DetailLevel::Medium).expect("the example builds");
        let b = example_composition(&wt, DetailLevel::Medium).expect("the example builds");
        assert_eq!(a, b, "two calls produce identical JSON");
    }

    #[test]
    fn is_a_composition_with_housekeeping() {
        let wt = demo_vitals();
        let comp = example_composition(&wt, DetailLevel::Required).expect("the example builds");
        assert_eq!(
            comp.get("_type").and_then(Value::as_str),
            Some("COMPOSITION")
        );
        assert!(comp.get("language").is_some(), "mandatory language present");
        assert!(
            comp.get("territory").is_some(),
            "mandatory territory present"
        );
        assert!(comp.get("composer").is_some(), "mandatory composer present");
        assert!(comp.get("category").is_some(), "mandatory category present");
        assert_eq!(
            comp.pointer("/composer/name").and_then(Value::as_str),
            Some("Example composer")
        );
        assert_eq!(
            comp.pointer("/archetype_details/template_id/value")
                .and_then(Value::as_str),
            Some(wt.template_id.as_str()),
            "self-describing template id"
        );
    }

    #[test]
    fn medium_populates_optional_content() {
        // The level's whole point: a template whose content chain is entirely
        // optional still yields a populated document at `medium` (the empty
        // `required` skeleton is the committable *minimum*, not the example).
        let wt = demo_vitals();
        let comp = example_composition(&wt, DetailLevel::Medium).expect("the example builds");
        let content = comp.get("content").and_then(Value::as_array);
        assert!(
            content.is_some_and(|c| !c.is_empty()),
            "medium example carries content entries"
        );
        assert!(
            leaf_count(&comp)
                > leaf_count(
                    &example_composition(&wt, DetailLevel::Required).expect("the example builds")
                ),
            "medium populates strictly more leaves than required"
        );
    }

    #[test]
    fn complete_demonstrates_repetition() {
        let wt = demo_vitals();
        let medium = example_composition(&wt, DetailLevel::Medium).expect("the example builds");
        let complete = example_composition(&wt, DetailLevel::Complete).expect("the example builds");
        assert!(
            leaf_count(&complete) > leaf_count(&medium),
            "complete adds second occurrences of repeating nodes"
        );
    }

    #[test]
    fn levels_are_monotonic() {
        let wt = demo_vitals();
        let required = leaf_count(
            &example_composition(&wt, DetailLevel::Required).expect("the example builds"),
        );
        let medium =
            leaf_count(&example_composition(&wt, DetailLevel::Medium).expect("the example builds"));
        let complete = leaf_count(
            &example_composition(&wt, DetailLevel::Complete).expect("the example builds"),
        );
        assert!(
            required <= medium && medium <= complete,
            "coverage grows with detail: required={required}, medium={medium}, complete={complete}"
        );
        assert!(
            complete > required,
            "a rich template exposes more leaves at complete than required \
             (required={required}, complete={complete})"
        );
    }

    #[test]
    fn output_populates_a_deterministic_uid() {
        let wt = demo_vitals();
        let input = example_composition(&wt, DetailLevel::Required).expect("the example builds");
        assert!(input.get("uid").is_none(), "input form has no uid");

        let output = || {
            let mut example =
                example_composition_tree(&wt, DetailLevel::Required).expect("the example builds");
            example
                .apply_output_uid(&wt.template_id)
                .expect("the uid applies");
            example.to_value()
        };
        let first = output();
        let uid = first
            .pointer("/uid/value")
            .and_then(Value::as_str)
            .expect("output uid");
        assert!(
            uid.ends_with("::example.server::1"),
            "OBJECT_VERSION_ID form: {uid}"
        );
        assert_eq!(
            first.pointer("/uid/_type").and_then(Value::as_str),
            Some("OBJECT_VERSION_ID")
        );

        // Deterministic across calls.
        assert_eq!(output().get("uid"), first.get("uid"));
    }

    fn range(
        min: Option<f64>,
        min_op: Option<&str>,
        max: Option<f64>,
        max_op: Option<&str>,
    ) -> WebTemplateRange {
        WebTemplateRange {
            min_op: min_op.map(str::to_owned),
            min: min.map(|m| json!(m)),
            max_op: max_op.map(str::to_owned),
            max: max.map(|m| json!(m)),
        }
    }

    #[test]
    fn pick_decimal_is_non_zero_and_in_range() {
        // Unconstrained: a plausible non-zero default, not 0.0.
        assert_eq!(pick_decimal(None), 10.0);
        // Both bounds present: the midpoint (never the min, never 0.0).
        assert_eq!(
            pick_decimal(Some(&range(Some(0.0), None, Some(10.0), None))),
            5.0
        );
        assert_eq!(
            pick_decimal(Some(&range(Some(60.0), None, Some(80.0), None))),
            70.0
        );
        // A range symmetric about zero must not yield the forbidden 0.0.
        let v = pick_decimal(Some(&range(Some(-5.0), None, Some(5.0), None)));
        assert!(
            v != 0.0 && (-5.0..=5.0).contains(&v),
            "in range, non-zero: {v}"
        );
        // Only a lower bound: at the floor when it is above zero, else the default.
        assert_eq!(
            pick_decimal(Some(&range(Some(50.0), None, None, None))),
            50.0
        );
        assert_eq!(
            pick_decimal(Some(&range(Some(0.0), None, None, None))),
            10.0
        );
        // Only an upper bound: below the ceiling, non-zero.
        assert_eq!(
            pick_decimal(Some(&range(None, None, Some(100.0), None))),
            10.0
        );
        assert_eq!(pick_decimal(Some(&range(None, None, Some(4.0), None))), 4.0);
        // Open bounds are honoured (`>` / `<` exclude the stated value).
        assert_eq!(
            pick_decimal(Some(&range(Some(0.0), Some(">"), None, None))),
            10.0
        );
        let hi = pick_decimal(Some(&range(None, None, Some(1.0), Some("<"))));
        assert!(hi < 1.0, "strictly below an open upper bound: {hi}");
    }

    #[test]
    fn pick_decimal_populated_magnitudes_are_non_zero() {
        fn collect(v: &Value, out: &mut Vec<f64>) {
            match v {
                Value::Object(m) => {
                    if m.get("_type").and_then(Value::as_str) == Some("DV_QUANTITY")
                        && let Some(x) = m.get("magnitude").and_then(Value::as_f64)
                    {
                        out.push(x);
                    }
                    m.values().for_each(|c| collect(c, out));
                }
                Value::Array(a) => a.iter().for_each(|e| collect(e, out)),
                _ => {}
            }
        }
        // A populated example must not seed a zero-valued quantity magnitude
        // (clinically unreal; defeats multiplicative jitter).
        let wt = demo_vitals();
        let comp = example_composition(&wt, DetailLevel::Medium).expect("the example builds");
        let mut mags = Vec::new();
        collect(&comp, &mut mags);
        assert!(!mags.is_empty(), "Demo Vitals exposes DV_QUANTITY leaves");
        assert!(
            mags.iter().all(|m| *m != 0.0),
            "no example magnitude is zero: {mags:?}"
        );
    }
}
