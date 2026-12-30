// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! RM → simplified tree, the template-driven flattener.
//!
//! Walks the [`WebTemplate`] beside the composition, typed or canonical JSON.
//! A child's RM values are located by the relative RM path between the two
//! `aqlPath`s, so the containers and wrappers of `simplified_formats/master04`
//! §Level Removal never appear as segments. Leaves emit per the
//! `master05-rm_mapping.adoc` tables; in-context metadata with a `ctx/` key emits
//! once as `ctx/…` (master06), and `category`, which has none, as a path key.
//!
//! Content the template has no path for refuses the document
//! ([`FlatError::ContentWithoutPath`]): a client that writes such a document
//! back would take that content out of the record.

#![expect(
    clippy::disallowed_types,
    reason = "the canonical-JSON value a 553|incomplete commit keeps is one of the two instance \
              forms the flattener reads, and a datum of the simplified wire is a JSON scalar \
              (#1694, #6003)"
)]

use std::borrow::Cow;

use openehr_rm::prelude::Composition;
use openehr_rm::v1_2::access::as_rm_object;
use openehr_rm::v1_2::typing::base_name;
use serde_json::Value;

use crate::flat::attribute_keys::{KeyForm, attribute_of_key};
use crate::flat::error::FlatError;
use crate::flat::instance::{Instance, at};
use crate::flat::left_out::{Extent, Reached};
use crate::flat::map;
use crate::flat::rmpath;
use crate::flat::room::Room;
use crate::flat::sim::{SimDocument, SimNode};
use crate::flat::typed::view;
use crate::flat::validation::node_ids::Mapped;
use crate::flat::webtemplate::model::{WebTemplate, WebTemplateNode};

/// Flatten a canonical-JSON composition into the simplified tree, driven by
/// `wt`. The result serializes to either wire variant via [`crate::flat::sim`].
/// What the tree repeats of `wt` is taken from `room`.
///
/// # Errors
/// [`FlatError::TooLarge`],
/// [`FlatError::Conversion`] if `composition` is not a JSON object, and
/// [`FlatError::ContentWithoutPath`] for content no path of `wt` reaches.
pub fn flatten_composition(
    composition: &Value,
    wt: &WebTemplate,
    room: &Room,
) -> Result<SimDocument, FlatError> {
    if !composition.is_object() {
        return Err(FlatError::Conversion(
            "composition must be a JSON object".to_owned(),
        ));
    }
    whole(flatten_instance(composition, wt, room), wt)
}

/// Flatten a typed composition into the simplified tree, driven by `wt`,
/// reading the RM through the reflective accessor with no canonical-JSON
/// value in between (#6003).
///
/// # Errors
/// [`FlatError::TooLarge`], and
/// [`FlatError::ContentWithoutPath`] for content no path of `wt` reaches.
pub fn flatten_typed(
    composition: &Composition,
    wt: &WebTemplate,
    room: &Room,
) -> Result<SimDocument, FlatError> {
    whole(
        flatten_instance(view(as_rm_object(composition)), wt, room),
        wt,
    )
}

/// What a walk made of a composition: the document, and the RM path of each
/// content it has no place for.
pub(crate) type Flattened = (SimDocument, Vec<String>);

/// The document of a walk that left nothing out.
///
/// # Errors
/// [`FlatError::ContentWithoutPath`] naming what it left out.
fn whole(
    flattened: Result<Flattened, FlatError>,
    wt: &WebTemplate,
) -> Result<SimDocument, FlatError> {
    let (doc, left_out) = flattened?;
    if left_out.is_empty() {
        return Ok(doc);
    }
    Err(FlatError::ContentWithoutPath {
        paths: left_out,
        template_id: wt.template_id.clone(),
    })
}

/// The walk both flatteners share.
///
/// # Errors
/// [`FlatError::TooLarge`].
pub(crate) fn flatten_instance<'a, I: Instance<'a>>(
    composition: I,
    wt: &'a WebTemplate,
    room: &'a Room,
) -> Result<Flattened, FlatError> {
    let mut doc = SimNode::default();
    let mut reached = Reached::within(room);
    match &wt.archetype_refs {
        Some(refs) => fill(Mapped::Node(composition, refs), wt, &mut doc, &mut reached),
        None => fill(composition, wt, &mut doc, &mut reached),
    }
    room.check()?;
    doc.prune_empty();
    let left_out = reached.left_out(composition);
    room.check()?;
    Ok((doc, left_out))
}

/// Emit the `ctx/` keys and the template walk of `composition` into `doc`.
fn fill<'a, I: Instance<'a>>(
    composition: I,
    wt: &WebTemplate,
    doc: &mut SimNode,
    reached: &mut Reached<'a>,
) {
    let ctx = doc.occurrence_mut("ctx", None);
    crate::flat::ctx_emit::emit(composition, ctx);
    let scheme_in_ctx = ctx.children.contains_key("id_scheme");
    let root = doc.occurrence_mut(&wt.tree.id, None);
    walk(&wt.tree, composition, root, reached);
    if let Some(setting) = composition.attr("context").and_then(|c| c.attr("setting"))
        && !crate::flat::ctx_emit::setting_fits_ctx(setting)
        && let Some(context) = wt.tree.children.iter().find(|c| c.aql_path == "/context")
    {
        let slot = root.occurrence_mut(&context.id, None);
        map::emit::emit_leaf(
            setting,
            "DV_CODED_TEXT",
            None,
            slot.occurrence_mut("setting", None),
        );
    }
    match composition.attr("composer") {
        Some(composer) if !map::parties::ref_type_survives(composer, "PERSON") => {
            if let Some(raw) = composer.to_raw() {
                root.occurrence_mut("composer", None).raw = Some(raw);
            }
        }
        Some(composer) if !map::parties::composer_fits_ctx(composer) => {
            map::parties::emit_party(composer, root.occurrence_mut("composer", None));
        }
        // NOTE: master06 §ID Namespace and Scheme, `ctx/id_scheme` is the default of every
        // reference, so beside one without a scheme the composer states its own on its path.
        Some(composer) if scheme_in_ctx && crate::flat::refs::any_without_scheme(root) => {
            map::parties::emit_party(composer, root.occurrence_mut("composer", None));
            crate::flat::ctx_emit::take_composer_back(doc.occurrence_mut("ctx", None));
        }
        _ => {}
    }
}

/// Whether an RM value's `_type` matches a web-template node's (possibly
/// generic) rm type (base-name comparison, e.g. `DV_INTERVAL<DV_QUANTITY>`).
fn type_matches<'a, I: Instance<'a>>(rm: I, rm_type: &str) -> bool {
    let want = rm_type.split('<').next().unwrap_or(rm_type);
    match rm.rm_type() {
        Some(actual) => actual == want,
        None => true,
    }
}

/// A composition-level in-context child whose FLAT surface is the `ctx/`
/// vocabulary (`master06-context_information.adoc`); `category` has no
/// `ctx/category`, so it stays a path key.
fn covered_by_ctx(node: &WebTemplateNode, child: &WebTemplateNode) -> bool {
    // `context` is always walked: its EVENT_CONTEXT leaves surface as `ctx/`
    // scalars, its `other_context` and `_`-attribute families as path keys
    // (master05 §EVENT_CONTEXT).
    if node.rm_type == "COMPOSITION"
        && matches!(child.id.as_str(), "language" | "territory" | "composer")
    {
        return true;
    }
    // Standard EVENT_CONTEXT fields (start_time, setting, participations, …)
    // surface via ctx/; only archetyped other_context content is tree data.
    if node.rm_type == "EVENT_CONTEXT" {
        return !child.aql_path.contains("other_context");
    }
    false
}

/// A per-entry in-context leaf that emits only when it differs from the `ctx/`
/// default.
fn is_default_entry_context<'a, I: Instance<'a>>(child: &WebTemplateNode, rm: I) -> bool {
    if child.in_context != Some(true) {
        return false;
    }
    match child.id.as_str() {
        // PARTY_SELF with no external_ref is the ENTRY.subject default
        // (`master05 §OBSERVATION` — "set to PARTY_SELF if not explicitly
        // set").
        "subject" => rm.rm_type() == Some("PARTY_SELF") && !rm.is_present("external_ref"),
        // ENTRY.language and encoding default from ctx (`master06 §Language and
        // Territory`); `ctx_emit::emit` handles diverging entries.
        "language" | "encoding" => true,
        // EVENT time / history origin surface via ctx/history_origin +
        // ctx/time only when they equal the derived defaults; a distinct
        // per-event time is real data and must stay a path key.
        _ => false,
    }
}

fn walk<'a, I: Instance<'a>>(
    node: &WebTemplateNode,
    rm: I,
    out: &mut SimNode,
    reached: &mut Reached<'a>,
) {
    if node.has_input() {
        // A value not conforming to the declared leaf type is embedded as `|raw`
        // (master04 §Raw canonical JSON).
        if !leaf_type_conforms(rm, &node.rm_type) || !map::emit::leaf_survives(rm) {
            out.raw = rm.to_raw();
            // A value `|raw` cannot carry either is left out, and said to be.
            if out.raw.is_some() {
                reached.mark(rm, Extent::Whole);
            }
            return;
        }
        reached.mark(rm, Extent::Whole);
        let list_open = node.inputs.iter().find_map(|i| i.list_open);
        map::emit::emit_leaf(rm, &node.rm_type, list_open, out);
        // Value-level `_` RM attributes of the leaf value itself
        // (`master05` per-type tables: `_normal_range`, `_mapping`, …).
        map::emit::emit_rm_attrs(rm, base_name(&node.rm_type), out);
        return;
    }
    reached.mark(rm, Extent::Node);
    // Container-level `_` RM attribute families (`master05` per-class
    // tables: `_uid`, `_link:i`, `_feeder_audit`, `_work_flow_id`, …).
    map::emit::emit_rm_attrs(rm, base_name(&node.rm_type), out);

    let names = name_fallback(node);
    let claimed = claimed_names(node);
    for (index, child) in node.children.iter().enumerate() {
        // master05 §ACTIVITY `/action_archetype_id`, §ACTION `/time` and
        // §OBSERVATION `/history_origin` are written by `emit_direct_rm_paths`.
        let direct = matches!(
            (node.rm_type.as_str(), child.id.as_str(), child.in_context),
            ("ACTIVITY", "action_archetype_id", _)
                | ("ACTION", "time", Some(true))
                | ("OBSERVATION", "history_origin", Some(true))
        );
        if !covered_by_ctx(node, child) && !direct {
            let claimed = claimed.get(index).map_or_default(Vec::as_slice);
            let target = (&mut *out, &mut *reached);
            walk_child(node, index, child, rm, target, (&names, claimed));
        }
    }
    emit_direct_rm_paths(node, rm, out);
    if !is_whole(node, rm, out)
        && let Some(raw) = rm.to_raw()
    {
        *out = SimNode::default();
        out.raw = Some(raw);
        reached.mark(rm, Extent::Whole);
        return;
    }
    drop_families_of_the_template(node, rm, out);
}

/// Drops each `_` family of `rm` whose attribute the walk wrote under a node of
/// the template.
///
/// NOTE: Simplified Formats master04, "RM Attributes prefix": `_` is for an attribute "not in
/// template", so one the template constrains has the path of its node.
fn drop_families_of_the_template<'a, I: Instance<'a>>(
    node: &WebTemplateNode,
    rm: I,
    out: &mut SimNode,
) {
    let class = rm.rm_type().unwrap_or_else(|| base_name(&node.rm_type));
    let written: Vec<String> = out
        .children
        .keys()
        .filter(|key| key.starts_with('_'))
        .filter(|key| {
            [KeyForm::Step, KeyForm::IndexedStep]
                .into_iter()
                .find_map(|form| attribute_of_key(class, key, form))
                .and_then(|row| row.rm_path.split('/').next())
                .is_some_and(|attr| emitted_child(node, out, attr).is_some())
        })
        .cloned()
        .collect();
    if !written.is_empty() {
        out.children.retain(|key, _| !written.contains(key));
    }
}

/// Whether `out` holds every attribute of `rm`, for a node of a class that
/// master05 also gives a `_` family. Such a node may constrain some parts only;
/// one with a part no path carries goes out as `|raw` (master04 §Raw canonical
/// JSON), as its family does.
fn is_whole<'a, I: Instance<'a>>(node: &WebTemplateNode, rm: I, out: &SimNode) -> bool {
    if !matches!(
        base_name(&node.rm_type),
        "PARTICIPATION" | "LINK" | "FEEDER_AUDIT" | "INSTRUCTION_DETAILS" | "OBJECT_REF"
    ) {
        return true;
    }
    rm.keys()
        .into_iter()
        .all(|attr| match emitted_child(node, out, attr) {
            // A container of the template may leave out parts of its own.
            Some(child) => child.has_input() || base_name(&child.rm_type) == "DV_INTERVAL",
            None => out.child(attr).is_some_and(|direct| !direct.is_empty()),
        })
}

/// The per-step id-only name-fallback table for `node`'s children, shared with
/// the archetype-conformance walk ([`rmpath::NameFallback`]).
fn name_fallback(node: &WebTemplateNode) -> Cow<'_, rmpath::NameFallback> {
    if let Some(plan) = &node.walk {
        return Cow::Borrowed(&plan.name_fallback);
    }
    let mut table = rmpath::name_fallback_from_paths(
        &node.aql_path,
        node.children
            .iter()
            .map(|c| c.aql_path.as_str())
            .chain(node.shared_ids.iter().map(|object| object.path.as_str())),
    );
    rmpath::beside_slots(&mut table, &node.closed_attributes, &node.shared_ids);
    Cow::Owned(table)
}

/// The names the siblings of each child of `node` claim, read from the walk
/// plan when the node has one ([`rmpath::claimed_names`]).
fn claimed_names(node: &WebTemplateNode) -> Cow<'_, [rmpath::ClaimedNames]> {
    if let Some(plan) = &node.walk {
        return Cow::Borrowed(&plan.claimed_names);
    }
    let relative = |path: &str| rmpath::relative(&node.aql_path, path);
    let paths: Vec<_> = node
        .children
        .iter()
        .map(|c| relative(&c.aql_path))
        .collect();
    let beside: Vec<_> = node.shared_ids.iter().map(|o| relative(&o.path)).collect();
    let room = Room::of(usize::MAX);
    Cow::Owned(rmpath::claimed_names(&paths, beside.iter(), &room))
}

/// The name rules of one child's path: the id-only fallback of its parent,
/// and the names its siblings claim at each step.
type NameRules<'a> = (&'a rmpath::NameFallback, &'a [Vec<String>]);

/// Emits every occurrence of one template child under its simplified slot.
///
/// Choice alternatives share one `aqlPath`, so an occurrence emits only under
/// the alternative whose RM type matches the value's `_type`.
fn walk_child<'a, I: Instance<'a>>(
    node: &WebTemplateNode,
    index: usize,
    child: &WebTemplateNode,
    rm: I,
    (out, reached): (&mut SimNode, &mut Reached<'a>),
    names: NameRules<'_>,
) {
    let rel = rmpath::child_segments(node, index, child);
    let in_choice = child.alt_json_id.is_some()
        || node
            .children
            .iter()
            .any(|c| c.id != child.id && c.aql_path == child.aql_path);
    // NOTE: no openEHR spec governs which of several same-type alternatives
    // carries a value in FLAT, our own design: the first one, so it is emitted once.
    if in_choice && shadowed_by_earlier_alternative(node, child) {
        return;
    }
    let occurrences = occurrences_of(child, rm, &rel, in_choice, names);
    if occurrences.is_empty() {
        return;
    }
    let indexed = child.is_repeating();
    for (i, occurrence) in occurrences.iter().enumerate() {
        if occurrence
            .value
            .is_some_and(|v| is_default_entry_context(child, v))
        {
            continue;
        }
        if !reached.room.take(child.id.len()) {
            return;
        }
        let slot = out.place_mut(&child.id, u32::try_from(i).unwrap_or(u32::MAX));
        if let Some(value) = occurrence.value {
            walk(child, value, slot, reached);
        }
        // The wrapping ELEMENT's `_` attribute family (`master05 §ELEMENT`).
        if let Some(element) = occurrence.element {
            reached.mark(element, Extent::Node);
            map::emit::emit_rm_attrs(element, "ELEMENT", slot);
        }
    }
    if indexed && let Some(placed) = out.children.get_mut(child.id.as_str()) {
        placed.indexed = true;
    }
}

/// Whether an earlier choice alternative of `node` shares `child`'s path and
/// RM type, and so already emits every value `child` would.
fn shadowed_by_earlier_alternative(node: &WebTemplateNode, child: &WebTemplateNode) -> bool {
    node.children
        .iter()
        .take_while(|c| !std::ptr::eq(*c, child))
        .any(|c| c.aql_path == child.aql_path && base_name(&c.rm_type) == base_name(&child.rm_type))
}

/// One emitted occurrence of a template child: the RM value plus the wrapping
/// `ELEMENT`, which owns the `master05 §ELEMENT` `_`-attribute rows, when no
/// template node of its own stands above the value and writes them.
struct Occurrence<I> {
    /// `None` for a value-less ELEMENT (RM data_structures §ELEMENT
    /// `Inv_null_flavour_indicated`).
    value: Option<I>,
    element: Option<I>,
}

/// The occurrences of template child `child` under RM value `rm`.
///
/// An ELEMENT-wrapped leaf resolves through its wrappers, so a value-less
/// null-flavoured ELEMENT is still reached (master05 §ELEMENT).
fn occurrences_of<'a, I: Instance<'a>>(
    child: &WebTemplateNode,
    rm: I,
    rel: &[openehr_rm::v1_2::paths::PathSegment],
    in_choice: bool,
    names: NameRules<'_>,
) -> Vec<Occurrence<I>> {
    let Some(wrappers) = value_step_owners(child, rm, rel, names) else {
        return rmpath::resolve_matched(rm, rel, names.0, names.1)
            .into_iter()
            .filter(|value| !in_choice || type_matches(*value, &child.rm_type))
            .map(|value| Occurrence {
                value: Some(value),
                element: None,
            })
            .collect();
    };
    // An ELEMENT with several value types is a node of its own, whose walk wrote
    // its `_` rows; its value is the one step below it (#8042).
    let compacted = rel.len() > 1;
    wrappers
        .into_iter()
        .filter_map(|wrapper| {
            let element = (compacted && wrapper.rm_type() == Some("ELEMENT")).then_some(wrapper);
            match wrapper.attr("value") {
                Some(value) if !in_choice || type_matches(value, &child.rm_type) => {
                    Some(Occurrence {
                        value: Some(value),
                        element,
                    })
                }
                Some(_) => None,
                // NOTE: RM data_structures §ELEMENT `Inv_null_flavour_indicated`
                // makes a value-less ELEMENT with no null flavour RM-invalid.
                //
                // NOTE: no openEHR spec governs a null-flavoured CHOICE — our
                // own design/extension: emitted once, under the first alternative.
                None => (element.is_some_and(|e| e.is_present("null_flavour"))
                    && (!in_choice || child.alt_json_id.is_none()))
                .then_some(Occurrence {
                    value: None,
                    element,
                }),
            }
        })
        .collect()
}

/// The RM nodes owning the final `value` step of an ELEMENT-wrapped value, a
/// leaf or an interval whose bounds are nodes, or `None` for a plain
/// value-driven resolution.
fn value_step_owners<'a, I: Instance<'a>>(
    child: &WebTemplateNode,
    rm: I,
    rel: &[openehr_rm::v1_2::paths::PathSegment],
    names: NameRules<'_>,
) -> Option<Vec<I>> {
    if !child.has_input() && base_name(&child.rm_type) != "DV_INTERVAL" {
        return None;
    }
    let (last, parents) = rel.split_last()?;
    (last.attribute == "value").then(|| rmpath::resolve_matched(rm, parents, names.0, names.1))
}

/// The template child of `node` under which the walk wrote RM attribute `attr`;
/// that realization wins over the direct path and over the `_` family.
fn emitted_child<'n>(
    node: &'n WebTemplateNode,
    out: &SimNode,
    attr: &str,
) -> Option<&'n WebTemplateNode> {
    node.children
        .iter()
        .enumerate()
        .find(|(index, c)| {
            let written = out.children.get(c.id.as_str());
            written.is_some_and(|w| w.occurrences.iter().any(|occ| !occ.is_empty()))
                && rmpath::child_segments(node, *index, c)
                    .first()
                    .is_some_and(|s| s.attribute == attr)
        })
        .map(|(_, child)| child)
}

/// Emit the direct RM-attribute paths the master05 tables declare on this node
/// but the OPT left unconstrained, the mirror of [`crate::flat::build`]'s
/// direct-path handling, unless the walk wrote it ([`emitted_child`]).
///
/// EVENT_CONTEXT `start_time` and `setting` surface through `ctx/` (master06;
/// [`crate::flat::ctx`]) instead.
fn emit_direct_rm_paths<'a, I: Instance<'a>>(node: &WebTemplateNode, rm: I, out: &mut SimNode) {
    match base_name(&node.rm_type) {
        "ACTION" => emit_action_paths(node, rm, out),
        // master05 §ISM_TRANSITION: the coded rows live on the transition node.
        "ISM_TRANSITION" => {
            for attr in ["current_state", "transition", "careflow_step"] {
                emit_direct_leaf(node, out, attr, "DV_CODED_TEXT", rm.attr(attr));
            }
        }
        "INSTRUCTION" => {
            emit_direct_leaf(node, out, "narrative", "DV_TEXT", rm.attr("narrative"));
        }
        "OBSERVATION" => emit_history_origin(rm, out),
        "ACTIVITY" => emit_activity_paths(node, rm, out),
        // NOTE: an abstract EVENT node holds whichever concrete event the data is
        // (RM data_structures master06 §EVENT), so an interval keeps its rows.
        "EVENT" if rm.rm_type() == Some("INTERVAL_EVENT") => {
            emit_interval_event_paths(node, rm, out);
        }
        "POINT_EVENT" | "EVENT" => {
            emit_direct_leaf(node, out, "time", "DV_DATE_TIME", rm.attr("time"));
        }
        "INTERVAL_EVENT" => emit_interval_event_paths(node, rm, out),
        // RM `participation.adoc` has `performer` 1..1, which a template need not name.
        // A part the direct path has no key for is left to [`is_whole`].
        "PARTICIPATION" => {
            let performer = rm.attr("performer").filter(|performer| {
                performer
                    .attr("relationship")
                    .is_none_or(map::emit::states_value_alone)
            });
            emit_direct_leaf(node, out, "performer", "PARTY_PROXY", performer);
            let mode = rm
                .attr("mode")
                .filter(|mode| map::emit::states_value_alone(*mode));
            emit_direct_leaf(node, out, "mode", "DV_CODED_TEXT", mode);
        }
        "DV_INTERVAL" => emit_interval_flags(rm, out),
        _ => {}
    }
}

/// Emits the four DV_INTERVAL flags of an interval whose bounds are template
/// nodes (master05 §DV_INTERVAL: "only in output if true", "only in output if
/// false"), plus any flag contradicting the build's derivation.
fn emit_interval_flags<'a, I: Instance<'a>>(rm: I, out: &mut SimNode) {
    for side in ["lower", "upper"] {
        let has_bound = rm.is_present(side);
        let unbounded = format!("{side}_unbounded");
        let included = format!("{side}_included");
        if let Some(flag) = rm.attr(&unbounded).and_then(Instance::as_bool)
            && (flag || flag == has_bound)
        {
            out.attrs.insert(unbounded.into(), Value::Bool(flag));
        }
        if let Some(flag) = rm.attr(&included).and_then(Instance::as_bool)
            && (!flag || flag != has_bound)
        {
            out.attrs.insert(included.into(), Value::Bool(flag));
        }
    }
}

/// Emits one datum under `name` unless the template-child walk already did.
fn emit_direct_leaf<'a, I: Instance<'a>>(
    node: &WebTemplateNode,
    out: &mut SimNode,
    name: &str,
    rm_type: &str,
    value: Option<I>,
) {
    if emitted_child(node, out, name).is_some() {
        return;
    }
    if let Some(v) = value {
        map::emit::emit_leaf(v, rm_type, None, out.occurrence_mut(name, None));
    }
}

/// Emits the ACTION rows the template left unconstrained (master05 §ACTION).
fn emit_action_paths<'a, I: Instance<'a>>(node: &WebTemplateNode, rm: I, out: &mut SimNode) {
    emit_direct_leaf(node, out, "time", "DV_DATE_TIME", rm.attr("time"));
    if emitted_child(node, out, "ism_transition").is_none()
        && let Some(ism) = rm.attr("ism_transition")
    {
        emit_ism_transition(ism, out.occurrence_mut("ism_transition", None));
    }
}

/// Emits `history_origin`, the nested `data.origin` (master05 §OBSERVATION),
/// unless the walk already produced it.
fn emit_history_origin<'a, I: Instance<'a>>(rm: I, out: &mut SimNode) {
    if !out.children.contains_key("history_origin")
        && let Some(origin) = at(rm, &["data", "origin", "value"]).and_then(Instance::to_value)
    {
        out.occurrence_mut("history_origin", None)
            .attrs
            .insert(Cow::Borrowed(""), origin);
    }
}

/// Emits the ACTIVITY rows the template left unconstrained (master05 §ACTIVITY).
fn emit_activity_paths<'a, I: Instance<'a>>(node: &WebTemplateNode, rm: I, out: &mut SimNode) {
    emit_direct_leaf(node, out, "timing", "DV_PARSABLE", rm.attr("timing"));
    // The `/.*/` default (master05 §ACTIVITY) is re-synthesised on build, so only
    // an explicit value is emitted.
    if emitted_child(node, out, "action_archetype_id").is_none()
        && let Some(aid) = rm.attr("action_archetype_id").and_then(Instance::as_str)
        && aid != "/.*/"
    {
        out.occurrence_mut("action_archetype_id", None)
            .attrs
            .insert(Cow::Borrowed(""), Value::String(aid.to_owned()));
    }
}

/// Emits the INTERVAL_EVENT rows the template left unconstrained (master05
/// §INTERVAL_EVENT).
fn emit_interval_event_paths<'a, I: Instance<'a>>(
    node: &WebTemplateNode,
    rm: I,
    out: &mut SimNode,
) {
    emit_direct_leaf(node, out, "time", "DV_DATE_TIME", rm.attr("time"));
    emit_direct_leaf(node, out, "width", "DV_DURATION", rm.attr("width"));
    emit_direct_leaf(
        node,
        out,
        "math_function",
        "DV_CODED_TEXT",
        rm.attr("math_function"),
    );
    // `|sample_count` (INTEGER) is a datum suffix on the event node itself, not
    // a sub-path — the section's second example spells it
    // `…/any_event:0|sample_count: 5`.
    if let Some(n) = rm.attr("sample_count").and_then(Instance::to_value) {
        out.attrs.insert(Cow::Borrowed("sample_count"), n);
    }
}

/// Emit an ISM_TRANSITION as its master05 sub-paths, the mirror of
/// [`crate::flat::build`]'s `build_ism_transition`.
///
/// The spelling is generic: `ISM_TRANSITION` is not `LOCATABLE` (RM
/// `org.openehr.rm.composition.ism_transition.adoc` §Inherit), as master05
/// §ISM_TRANSITION's own example shows.
fn emit_ism_transition<'a, I: Instance<'a>>(ism: I, out: &mut SimNode) {
    for attr in ["current_state", "transition", "careflow_step"] {
        if let Some(cs) = ism.attr(attr) {
            map::emit::emit_leaf(cs, "DV_CODED_TEXT", None, out.occurrence_mut(attr, None));
        }
    }
    map::emit::emit_rm_attrs(ism, "ISM_TRANSITION", out);
}

/// Whether an RM leaf value's `_type` conforms to the declared leaf type,
/// DV_TEXT/DV_CODED_TEXT (master04 §Open Value-Sets) and the PARTY_PROXY family
/// included.
fn leaf_type_conforms<'a, I: Instance<'a>>(rm: I, declared: &str) -> bool {
    let Some(actual) = rm.rm_type() else {
        return true;
    };
    let declared = base_name(declared);
    if actual == declared {
        return true;
    }
    matches!(
        (declared, actual),
        ("DV_TEXT", "DV_CODED_TEXT")
            | ("DV_CODED_TEXT", "DV_TEXT")
            | (
                "PARTY_PROXY",
                "PARTY_SELF" | "PARTY_IDENTIFIED" | "PARTY_RELATED"
            )
    )
}
