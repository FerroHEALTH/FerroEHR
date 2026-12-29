// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A node's constraint paths compiled once per template: each step's name
//! fallback, each sibling group's selector, and the container prefixes the
//! constraints share, so the walk reaches a container once per instance node
//! and makes no lookup by name. No openEHR spec governs it: our own design.

use openehr_rm::v1_2::paths::{PathSegment, Predicate};

use super::declared::rm_declares_attribute;
use super::{SiblingNameIndex, group_occurrences, is_locatable};
use crate::flat::instance::{Instance, matches};
use crate::flat::rmpath::{NameFallback, fallback_allowed};
use crate::flat::webtemplate::constraint::{WebTemplateClosedAttribute, WebTemplateExistence};
use crate::flat::webtemplate::model::WebTemplateNode;

/// The bytes of an id a [`mark`] holds.
const MARKED: usize = 7;

/// A word that differs for most different ids, and for any two of which one is
/// no longer than [`MARKED`]: the length of `id`, at most 255, and its last
/// seven bytes, where the codes of one archetype differ.
pub(crate) fn mark(id: &str) -> u64 {
    let len = u8::try_from(id.len()).unwrap_or(u8::MAX);
    id.bytes()
        .rev()
        .take(MARKED)
        .fold(u64::from(len), |word, byte| (word << 8) | u64::from(byte))
}

/// An `archetype_node_id` the plan asks for, with its [`mark`] beside it, so a
/// member under another id is passed over with no read of the text, and one
/// under an at-code is taken with none.
#[derive(Debug, Clone)]
pub(crate) struct Id {
    mark: u64,
    text: Box<str>,
}

impl Id {
    fn new(text: &str) -> Self {
        Self {
            mark: mark(text),
            text: text.into(),
        }
    }

    /// Whether `other`, whose mark is `mark`, is this id.
    pub(crate) fn is(&self, other: Option<&str>, mark: u64) -> bool {
        self.mark == mark && (matches!(self.text.len(), 1..=MARKED) || other == Some(&*self.text))
    }
}

/// The position and predicate of one path step, with `archetype_node_id`
/// split out so the id a [`Members`] list read once answers it.
#[derive(Debug, Clone)]
struct Filter {
    position: Option<usize>,
    id: Option<Id>,
    /// The conjuncts besides the id and the position, when there are any.
    rest: Option<Box<Predicate>>,
}

impl Filter {
    fn new(predicate: &Predicate) -> Self {
        let mut rest = predicate.clone();
        rest.position = None;
        let id = rest.archetype_node_id.take().map(|text| Id::new(&text));
        Self {
            position: predicate.position,
            id,
            rest: (!rest.is_empty()).then(|| Box::new(rest)),
        }
    }

    fn admits<'i, I: Instance<'i>>(&self, member: &Member<'i, I>) -> bool {
        if let Some(want) = &self.id
            && !want.is(member.id, member.mark)
        {
            return false;
        }
        self.rest
            .as_ref()
            .is_none_or(|rest| matches(rest, member.node))
    }

    /// Appends what [`crate::flat::instance::select_children`] selects with
    /// this step from the attribute `members` lists.
    fn pick<'i, I: Instance<'i>>(&self, members: &Members<'i, I>, out: &mut Vec<I>) {
        let admitted = |member: &&Member<'i, I>| self.admits(member);
        if let (None, Some(want), false) = (self.position, &self.id, members.by_id.is_empty()) {
            out.extend(
                members
                    .marked(want.mark)
                    .filter_map(|&i| members.items.get(i))
                    .filter(admitted)
                    .map(|member| member.node),
            );
            return;
        }
        match self.position {
            Some(position) if members.many => out.extend(
                position
                    .checked_sub(1)
                    .and_then(|i| members.items.get(i))
                    .filter(admitted)
                    .map(|member| member.node),
            ),
            Some(position) if position != 1 => {}
            _ => out.extend(
                members
                    .items
                    .iter()
                    .filter(admitted)
                    .map(|member| member.node),
            ),
        }
    }
}

/// One value an attribute of a container holds, with its `archetype_node_id`
/// and the [`mark`] of that id, zero for a value without one.
#[derive(Debug)]
struct Member<'i, I> {
    node: I,
    id: Option<&'i str>,
    mark: u64,
}

/// The values one attribute of a container holds, each with its
/// `archetype_node_id`.
#[derive(Debug)]
pub(crate) struct Members<'i, I> {
    /// Whether the attribute is a container.
    many: bool,
    items: Vec<Member<'i, I>>,
    /// The indices into `items` ordered by mark, then by position; empty for a
    /// list short enough to scan.
    by_id: Vec<usize>,
}

/// The list length from which [`Members`] orders its ids for a lookup.
const INDEXED_FROM: usize = 8;

impl<'i, I: Instance<'i>> Members<'i, I> {
    /// Reads `attribute` of `container` once.
    pub(crate) fn of(container: I, attribute: &str) -> Self {
        let read = |node: I| {
            let id = node.str_at("archetype_node_id");
            Member {
                node,
                id,
                mark: id.map_or(0, mark),
            }
        };
        let mut items = Vec::new();
        let many = container.each_member(attribute, &mut |node| items.push(read(node)));
        if !many {
            items.extend(container.attr(attribute).map(read));
        }
        let mut by_id = Vec::new();
        if items.len() >= INDEXED_FROM {
            by_id.extend(0..items.len());
            by_id.sort_by_key(|&i| items.get(i).map_or(0, |member| member.mark));
        }
        Self { many, items, by_id }
    }

    fn mark(&self, index: usize) -> u64 {
        self.items.get(index).map_or(0, |member| member.mark)
    }

    /// The members with `mark`, off the ordered ids of a list long enough to
    /// have them.
    fn marked(&self, mark: u64) -> impl Iterator<Item = &usize> {
        let start = self.by_id.partition_point(|&i| self.mark(i) < mark);
        let same = self.by_id.iter().skip(start);
        same.take_while(move |&&i| self.mark(i) == mark)
    }

    /// Whether a member may be under `id`.
    fn may_hold(&self, id: &Id) -> bool {
        if self.by_id.is_empty() {
            self.items.iter().any(|member| member.mark == id.mark)
        } else {
            self.marked(id.mark).next().is_some()
        }
    }
}

/// One compiled path step or sibling identity.
#[derive(Debug, Clone)]
pub(crate) struct Selector {
    attribute: String,
    primary: Filter,
    /// The id-only retry when the primary filter selects nothing and the
    /// step's name is redundant ([`fallback_allowed`]).
    fallback: Option<Box<Filter>>,
    /// The names a same-id sibling claims, which this one leaves out.
    excluded: Box<[String]>,
}

impl Selector {
    /// A path step under the name fallback `table`, as
    /// [`crate::flat::rmpath::navigate_matched`] takes it.
    fn step(seg: &PathSegment, table: &NameFallback) -> Self {
        let allow = fallback_allowed(table, seg);
        Self::with_fallback(seg, allow, Vec::new())
    }

    /// A sibling identity, same-`archetype_node_id` siblings routed by
    /// `name` under `names` (RM common `master03-archetyped_package.adoc`
    /// §"The `LOCATABLE` class"; BASE `master11-paths.adoc` §"Using a
    /// Name-based Predicate").
    ///
    /// A name-qualified sibling of a name-differentiated identity matches
    /// strictly, the unqualified one takes the residue, and an identity
    /// absent from `names` matches with the id-only fallback on.
    pub(crate) fn identity(seg: &PathSegment, names: &SiblingNameIndex) -> Self {
        let claimed = seg
            .predicate
            .archetype_node_id
            .as_ref()
            .and_then(|id| names.get(&(seg.attribute.clone(), id.clone())));
        match (seg.predicate.name_value.as_ref(), claimed) {
            (Some(_), Some(_)) => Self::with_fallback(seg, false, Vec::new()),
            (None, Some(claimed)) => Self::with_fallback(seg, false, claimed.clone()),
            (_, None) => Self::with_fallback(seg, true, Vec::new()),
        }
    }

    /// The identity of a wrapper the Web Template hoisted away.
    ///
    /// Its bounds hold for every node under its id, whatever the runtime name (RM
    /// common `locatable.adoc`), unless a sibling of `names` shares the id.
    fn wrapper(seg: &PathSegment, names: &SiblingNameIndex) -> Self {
        let shared = seg
            .predicate
            .archetype_node_id
            .as_ref()
            .is_some_and(|id| names.contains_key(&(seg.attribute.clone(), id.clone())));
        let mut own = seg.clone();
        if !shared {
            own.predicate.name_value = None;
        }
        Self::identity(&own, names)
    }

    fn with_fallback(seg: &PathSegment, allow: bool, excluded: Vec<String>) -> Self {
        let fallback = (allow && seg.predicate.name_value.is_some()).then(|| {
            let mut id_only = seg.predicate.clone();
            id_only.name_value = None;
            Box::new(Filter::new(&id_only))
        });
        Self {
            attribute: seg.attribute.clone(),
            primary: Filter::new(&seg.predicate),
            fallback,
            excluded: excluded.into_boxed_slice(),
        }
    }

    /// The attribute the selector reads.
    pub(crate) fn attribute(&self) -> &str {
        &self.attribute
    }

    /// Whether the selector names an `archetype_node_id`.
    fn has_id(&self) -> bool {
        self.primary.id.is_some()
    }

    /// The values the selector takes from `members`, in document order.
    pub(crate) fn select<'i, I: Instance<'i>>(&self, members: &Members<'i, I>) -> Vec<I> {
        let mut out = Vec::new();
        self.primary.pick(members, &mut out);
        if !self.excluded.is_empty() {
            out.retain(|node| {
                node.attr("name")
                    .and_then(|n| n.str_at("value"))
                    .is_none_or(|name| !self.excluded.iter().any(|e| e == name))
            });
        }
        // The fallback asks for the same id, so with no member under it there is
        // nothing to retry, as for most places of a template.
        if out.is_empty()
            && self
                .primary
                .id
                .as_ref()
                .is_none_or(|id| members.may_hold(id))
            && let Some(fallback) = &self.fallback
        {
            fallback.pick(members, &mut out);
        }
        out
    }
}

/// Compiles `segs` as steps under the name fallback `table`.
pub(crate) fn steps(segs: &[PathSegment], table: &NameFallback) -> Vec<Selector> {
    segs.iter().map(|seg| Selector::step(seg, table)).collect()
}

/// Appends every value `steps` reach from `node`, in document order.
pub(crate) fn reach<'i, I: Instance<'i>>(node: I, steps: &[Selector], out: &mut Vec<I>) {
    let Some((step, rest)) = steps.split_first() else {
        out.push(node);
        return;
    };
    for child in step.select(&Members::of(node, &step.attribute)) {
        reach(child, rest, out);
    }
}

/// A sibling group compiled: the member source its identity reads, its
/// selectors, and what the walk asks of the group's template nodes before it
/// knows whether the instance holds one. Most places of a template are empty in
/// an instance, and an empty one opens no template node.
#[derive(Debug, Clone)]
pub(crate) struct GroupPlan {
    /// The group's first template node, by its index in
    /// [`WebTemplateNode::children`].
    pub(crate) first: usize,
    /// The nodes after it, the alternatives of a polymorphic place.
    pub(crate) others: Box<[usize]>,
    /// The member source of the identity ([`Compiled::sources`]).
    pub(crate) source: usize,
    /// The least and most members the group may have, `-1` for no upper limit;
    /// `None` where no occurrences apply. They apply to a `LOCATABLE` its
    /// archetype node identifies; a plain RM attribute follows RM cardinality.
    pub(crate) occurrences: Option<(i32, i32)>,
    /// Whether the group is the `value` of the ELEMENT its identity selects.
    pub(crate) is_value: bool,
    /// The identity as the template writes it, or with its predicate dropped for
    /// a node only its position identifies (only `LOCATABLE` carries
    /// `archetype_node_id`).
    pub(crate) identity: Selector,
    /// The steps past the identity.
    pub(crate) trailing: Box<[Selector]>,
}

/// A group of hoisted-wrapper slot constraints sharing one absolute path.
#[derive(Debug, Clone)]
pub(crate) struct SlotPlan {
    /// The container prefix.
    pub(crate) prefix: usize,
    pub(crate) identity: Selector,
    /// The allowed RM types, in first-seen order, which the refusal lists.
    pub(crate) allowed: Vec<String>,
    /// The absolute slot path, which the refusal names.
    pub(crate) path: String,
    /// The least and most members a container may hold for the whole group;
    /// `None` where the attribute's existence bounds them.
    pub(crate) occurrences: Option<(i32, i32)>,
}

/// A closed attribute compiled.
#[derive(Debug, Clone)]
pub(crate) struct ClosedPlan {
    /// The container prefix.
    pub(crate) prefix: usize,
    pub(crate) attribute: Box<str>,
    /// The ids of its fixed siblings, index-aligned with
    /// [`WebTemplateClosedAttribute::allowed_ids`], side by side so that a
    /// child is told from its siblings with no read of their texts.
    pub(crate) allowed: Box<[Id]>,
}

/// A node's constraint paths compiled. A constraint vector is index-aligned
/// with the node's own, `None` for a constraint the walk skips.
#[derive(Debug, Clone, Default)]
pub(crate) struct Compiled {
    /// The distinct container prefixes.
    pub(crate) prefixes: Vec<Vec<Selector>>,
    /// The distinct `(prefix, attribute)` pairs the group identities read.
    pub(crate) sources: Vec<(usize, String)>,
    /// The child groups, in first-seen order.
    pub(crate) groups: Vec<GroupPlan>,
    /// The slot groups, in first-seen order.
    pub(crate) slots: Vec<SlotPlan>,
    /// Per existence constraint that makes an attribute mandatory, its prefix
    /// and the attribute. One no RM class declares cannot be present;
    /// [`super::unenforceable_existence_constraints`] reports it instead.
    pub(crate) existence: Vec<Option<(usize, Box<str>)>>,
    /// Per cardinality constraint, its prefix and last step.
    pub(crate) cardinalities: Vec<Option<(usize, PathSegment)>>,
    /// Per closed attribute, its plan.
    pub(crate) closed: Vec<Option<ClosedPlan>>,
}

/// Builds [`Compiled`], deduplicating the prefixes and member sources.
pub(crate) struct Compiler<'a> {
    table: &'a NameFallback,
    keys: Vec<&'a [PathSegment]>,
    out: Compiled,
}

impl<'a> Compiler<'a> {
    pub(crate) fn new(table: &'a NameFallback) -> Self {
        Self {
            table,
            keys: Vec::new(),
            out: Compiled::default(),
        }
    }

    /// The prefix index of `segs`.
    fn prefix(&mut self, segs: &'a [PathSegment]) -> usize {
        if let Some(i) = self.keys.iter().position(|k| *k == segs) {
            return i;
        }
        self.keys.push(segs);
        self.out.prefixes.push(steps(segs, self.table));
        self.keys.len() - 1
    }

    /// The prefix of a constraint path, everything before its last segment,
    /// and that segment.
    fn constraint(&mut self, segs: &'a [PathSegment]) -> Option<(usize, &'a PathSegment)> {
        let (last, intermediate) = segs.split_last()?;
        Some((self.prefix(intermediate), last))
    }

    /// Compiles the existence constraint `ex` at `segs`, which are empty for a
    /// path not under the node's own.
    pub(crate) fn existence(&mut self, ex: &WebTemplateExistence, segs: &'a [PathSegment]) {
        let binds = |last: &PathSegment| ex.min >= 1 && rm_declares_attribute(&last.attribute);
        let plan = segs
            .last()
            .is_some_and(binds)
            .then(|| self.constraint(segs))
            .flatten()
            .map(|(prefix, last)| (prefix, last.attribute.as_str().into()));
        self.out.existence.push(plan);
    }

    /// Compiles the cardinality constraint at `segs`, as [`Self::existence`].
    pub(crate) fn cardinality(&mut self, segs: &'a [PathSegment]) {
        let plan = self
            .constraint(segs)
            .map(|(prefix, last)| (prefix, last.clone()));
        self.out.cardinalities.push(plan);
    }

    /// Compiles the closed attribute `ca` at `segs`, as [`Self::existence`].
    pub(crate) fn closed(&mut self, ca: &WebTemplateClosedAttribute, segs: &'a [PathSegment]) {
        let plan = self.constraint(segs).map(|(prefix, last)| ClosedPlan {
            prefix,
            attribute: last.attribute.as_str().into(),
            allowed: ca.allowed_ids.iter().map(|id| Id::new(id)).collect(),
        });
        self.out.closed.push(plan);
    }

    /// Compiles one child group over `segs` under the sibling index `names`, its
    /// template nodes the `members` of `children`. The walk skips a group with
    /// no `segs`.
    ///
    /// A `wrapped` group is an attribute of a hoisted wrapper, whose own plan
    /// counts the wrapper: an optional event that is left out owes no `offset`.
    pub(crate) fn group(
        &mut self,
        segs: &'a [PathSegment],
        names: &SiblingNameIndex,
        members: &[usize],
        children: &[WebTemplateNode],
        wrapped: bool,
    ) {
        let plan = (!segs.is_empty()).then(|| {
            let (first, others) = members.split_first()?;
            let members: Vec<_> = members.iter().filter_map(|&i| children.get(i)).collect();
            let identity = segs
                .iter()
                .rposition(|s| !s.predicate.is_empty())
                .unwrap_or(segs.len() - 1);
            let (head, tail) = segs.split_at(identity);
            let (id_seg, trailing) = tail.split_first()?;
            let prefix = self.prefix(head);
            let key = (prefix, id_seg.attribute.clone());
            let source = self
                .out
                .sources
                .iter()
                .position(|s| *s == key)
                .unwrap_or_else(|| {
                    self.out.sources.push(key);
                    self.out.sources.len() - 1
                });
            let first_type = members.first().map_or("", |c| c.rm_type.as_str());
            let locatable = !trailing.is_empty() || is_locatable(first_type);
            let selector = if locatable {
                Selector::identity(id_seg, names)
            } else {
                let mut stripped = id_seg.clone();
                stripped.predicate = Predicate::default();
                Selector::identity(&stripped, names)
            };
            let apply = locatable
                && !wrapped
                && selector.has_id()
                && !members.iter().any(|c| c.in_context == Some(true));
            Some(GroupPlan {
                first: *first,
                others: others.into(),
                source,
                occurrences: apply.then(|| group_occurrences(&members)),
                is_value: matches!(
                    trailing,
                    [value] if value.attribute == "value" && value.predicate.is_empty()
                ),
                identity: selector,
                trailing: steps(trailing, self.table).into_boxed_slice(),
            })
        });
        self.out.groups.extend(plan.flatten());
    }

    /// Compiles one slot group over `segs` under the sibling index `names`: the
    /// `allowed` types and the `occurrences` at `path`. The walk skips a group with
    /// no `segs`.
    pub(crate) fn slot(
        &mut self,
        segs: &'a [PathSegment],
        names: &SiblingNameIndex,
        allowed: Vec<String>,
        path: &str,
        occurrences: Option<(i32, i32)>,
    ) {
        let plan = self.constraint(segs).map(|(prefix, last)| SlotPlan {
            prefix,
            identity: Selector::wrapper(last, names),
            allowed,
            occurrences,
            path: path.to_owned(),
        });
        self.out.slots.extend(plan);
    }

    pub(crate) fn finish(self) -> Compiled {
        self.out
    }
}

/// The containers and member lists one instance node's constraints read,
/// each computed on first use.
pub(crate) struct Frame<'i, I> {
    containers: Vec<Option<Vec<I>>>,
    members: Vec<Option<Vec<Members<'i, I>>>>,
}

impl<'i, I: Instance<'i>> Frame<'i, I> {
    pub(crate) fn new(compiled: &Compiled) -> Self {
        Self {
            containers: std::iter::repeat_with(|| None)
                .take(compiled.prefixes.len())
                .collect(),
            members: std::iter::repeat_with(|| None)
                .take(compiled.sources.len())
                .collect(),
        }
    }

    /// Computes the containers of `prefix` below `node`.
    fn ensure_prefix(&mut self, compiled: &Compiled, node: I, prefix: usize) {
        let Some(slot) = self.containers.get_mut(prefix) else {
            return;
        };
        if slot.is_none() {
            let mut out = Vec::new();
            if let Some(steps) = compiled.prefixes.get(prefix) {
                reach(node, steps, &mut out);
            }
            *slot = Some(out);
        }
    }

    /// The containers of `prefix` below `node`.
    pub(crate) fn containers(&mut self, compiled: &Compiled, node: I, prefix: usize) -> &[I] {
        self.ensure_prefix(compiled, node, prefix);
        self.containers
            .get(prefix)
            .and_then(Option::as_deref)
            .unwrap_or_default()
    }

    /// The member lists of `source`, one per container of its prefix.
    pub(crate) fn members(
        &mut self,
        compiled: &Compiled,
        node: I,
        source: usize,
    ) -> &[Members<'i, I>] {
        let Some((prefix, attribute)) = compiled.sources.get(source) else {
            return &[];
        };
        if self.members.get(source).is_some_and(Option::is_none) {
            self.ensure_prefix(compiled, node, *prefix);
            let lists = self
                .containers
                .get(*prefix)
                .and_then(Option::as_deref)
                .unwrap_or_default()
                .iter()
                .map(|container| Members::of(*container, attribute))
                .collect();
            if let Some(slot) = self.members.get_mut(source) {
                *slot = Some(lists);
            }
        }
        self.members
            .get(source)
            .and_then(Option::as_deref)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::{Id, mark};

    /// An id is itself and no other: not one of the same length and tail, not
    /// one whose length differs by a whole byte's range, and not a missing one.
    #[test]
    fn an_id_is_told_from_every_other() {
        let tail = "openEHR-EHR-CLUSTER.at0004.1";
        let wide = format!("{}t0004.1", "x".repeat(256));
        let ids = [
            "at0004",
            "at0005",
            "at0004.1",
            "t0004.1",
            "4",
            "",
            "openEHR-EHR-SECTION.at0004.1",
            tail,
            &wide,
        ];
        for asked in ids {
            let id = Id::new(asked);
            for given in ids {
                assert_eq!(
                    id.is(Some(given), mark(given)),
                    asked == given,
                    "{asked} against {given}"
                );
            }
            assert!(!id.is(None, 0), "{asked} against a value without an id");
        }
    }
}
