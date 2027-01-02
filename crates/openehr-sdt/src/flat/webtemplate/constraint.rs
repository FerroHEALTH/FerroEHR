// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The template constraints a Web Template node captures beside its document,
//! read by the validation walk and the composition builder; none is serialized.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use indexmap::IndexMap;
use openehr_its::adl14_slot::{self, AssertionMatch};

use crate::flat::validation::subtype;

/// An AOM 1.4 `C_ATTRIBUTE.existence` constraint on a single RM attribute
/// (`master04-constraint_model_package.adoc` §existence).
///
/// `path` is `{node aqlPath}/{rm_attribute_name}`; `max == -1` is unbounded.
#[derive(Debug, Clone)]
pub struct WebTemplateExistence {
    /// The existence lower bound; `>= 1` means the attribute is mandatory.
    pub min: i32,
    /// The existence upper bound; `-1` means unbounded.
    pub max: i32,
    /// Absolute archetype path of the constrained attribute (`{node aqlPath}/{rm_attribute_name}`).
    pub path: String,
}

/// A hoisted-wrapper type narrowing: instance nodes matched at `path` must
/// conform to `rm_type`, or to one of the same-path alternatives.
#[derive(Debug, Clone)]
pub struct WebTemplateSlot {
    /// Absolute archetype path of the hoisted wrapper constraint.
    pub path: String,
    /// The wrapper's constrained RM type (`ITEM_LIST`, `POINT_EVENT`, …; an
    /// abstract type such as `ITEM_STRUCTURE` admits every concrete subtype).
    pub rm_type: String,
    /// The hoisted wrapper's name, from the term definition of its node id (RM
    /// common `master03-archetyped_package.adoc` §"The LOCATABLE class").
    pub name: Option<String>,
    /// The least and most instances a container may hold of the wrapper; `None`
    /// for one under a single-valued attribute, which its existence bounds (ADL
    /// 1.4 `master05-cadl.adoc` §Occurrences).
    pub occurrences: Option<(i32, i32)>,
}

/// A `C_CODE_PHRASE` code-list constraint on a coded RM attribute of a leaf;
/// `terminology` `None` means `local`, and no `codes` any code of it.
#[derive(Debug, Clone)]
pub struct WebTemplateCodeList {
    /// The constrained RM attribute name (e.g. `media_type`).
    pub attr: String,
    /// The constrained terminology id; `None` means the archetype-`local` terminology.
    pub terminology: Option<String>,
    /// The allowed `code_string`s.
    pub codes: Vec<String>,
}

/// An archetype constraint binding in force on a coded leaf.
///
/// A `CONSTRAINT_REF` is resolved by a query into an external service (AOM 1.4
/// `master04-constraint_model_package.adoc` §Reference Objects;
/// `AM/docs/ADL1.4/master08-adl.adoc` §Constraint_bindings), so the web template
/// records what must be asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebTemplateConstraintBinding {
    /// The RM attribute of this leaf holding the coded value the binding
    /// constrains (`defining_code` for a `DV_CODED_TEXT`; empty when the node
    /// itself IS the `CODE_PHRASE` proxy).
    pub attr: String,
    /// The archetype constraint code (`ac0004`) the binding is keyed by.
    pub ac_code: String,
    /// The terminology the binding names (the `ConstraintBindingSet`
    /// `terminology`, e.g. `SNOMED-CT`, `LOINC`).
    pub terminology: String,
    /// The bound terminology-query URI whose result is the admissible value
    /// set.
    pub query_uri: String,
}

/// A structural stub for a constrained structural attribute.
///
/// The node-identified child the template constrains `data`, `description`,
/// `protocol` or `state` with, kept so the builder can fill the dropped
/// attribute with that identity (AOM 1.4 `master04-constraint_model_package.adoc`
/// §`Valid_value`).
#[derive(Debug, Clone)]
pub struct WebTemplateStructuralStub {
    /// The constrained RM attribute name (`data`, `description`, `protocol`,
    /// `state`).
    pub attr: String,
    /// Absolute archetype path of the constrained attribute
    /// (`{owner aqlPath}/{attr}`), so the stub stays addressable after the
    /// compactor re-homes it onto an ancestor.
    pub path: String,
    /// The constrained structural RM type (`ITEM_TREE`, `HISTORY`, …).
    pub rm_type: String,
    /// The constraint's archetype node id (`atNNNN`, or an archetype id at a root).
    pub node_id: String,
    /// The rubric text for `node_id` from the archetype `term_definitions`, when
    /// present.
    pub name: Option<String>,
}

/// A closed-archetype constraint on one attribute: an archetyped instance child
/// at `path` must match one of `allowed_ids` or an open slot in `slots`.
#[derive(Debug, Clone)]
pub struct WebTemplateClosedAttribute {
    /// Absolute archetype path of the constrained attribute (`{node aqlPath}/{attr}`).
    pub path: String,
    /// Fixed sibling identities (constraint `node_id`s at at-code level, or the
    /// `archetype_id` of a `C_ARCHETYPE_ROOT` / `ARCHETYPE_INTERNAL_REF`).
    pub allowed_ids: Vec<String>,
    /// The `rm_type_name` of each object constraint in `allowed_ids`, index
    /// for index: a child matching an id must also conform to that RM type.
    pub allowed_rm_types: Vec<String>,
    /// Open `ARCHETYPE_SLOT`s under this attribute.
    pub slots: Vec<WebTemplateArchetypeSlot>,
}

impl WebTemplateClosedAttribute {
    /// Whether an open slot of the attribute takes an instance of the archetype
    /// `id`, which the attribute constrains by name or by identity too.
    pub(crate) fn slot_takes(&self, id: &str) -> bool {
        // A slot is filled by an archetype, whose id has dashes and an at-code none.
        id.contains('-')
            && self
                .allowed_ids
                .iter()
                .zip(&self.allowed_rm_types)
                .any(|(own, rm_type)| {
                    own == id && self.slots.iter().any(|slot| slot.admits(rm_type, id))
                })
    }
}

/// The objects a container attribute constrains at one archetype path, kept where
/// something beside them in the container has their id too.
///
/// Each object keeps its own occurrences (AOM 1.4
/// `master04-constraint_model_package.adoc` §occurrences), also one the Web
/// Template has no node for.
#[derive(Debug, Clone)]
pub(crate) struct WebTemplateSharedId {
    /// Their `archetype_node_id`.
    id: String,
    /// Their absolute archetype path, with the name where the template fixes one.
    pub(crate) path: String,
    /// The least and most instances of them a container may hold, `-1` for no
    /// upper limit.
    pub(crate) occurrences: (i32, i32),
    /// Whether more than one object stands at the path.
    pub(crate) several: bool,
    /// How they stand in their attribute.
    pub(crate) place: Place,
    /// Whether another object of the container has their id, at this path or under
    /// another name.
    beside: bool,
    /// The name the template fixes for them.
    pub(crate) name: Option<FixedName>,
    /// Every name the template admits for them, none where the name is free.
    names: Vec<FixedName>,
}

/// How an object stands in its attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// Among the nodes of a container.
    Container,
    /// As the one object of an attribute of one value, or in a container that states no
    /// cardinality. The other constraints of the attribute count it.
    Single,
    /// As one of several objects of an attribute of one value: "alternatives in the case
    /// of singular attributes" (AOM 1.4 `c_attribute.adoc`, `children`). None of them has
    /// to be there.
    Alternative,
}

/// Takes the lower limit of `slots`, which stand among the alternatives of an attribute of
/// one value ([`Place::Alternative`]): none of them has to be filled.
pub(super) fn alternatives(slots: &mut [WebTemplateArchetypeSlot]) {
    for slot in slots {
        slot.min = 0;
    }
}

/// The terminology id of an archetype's own terms, as in `[local::at0001]` (ADL 1.4
/// `master05-cadl.adoc`).
pub(crate) const OWN_TERMS: &str = "local";

/// A name a template admits for an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FixedName {
    pub(crate) text: String,
    /// The term of the archetype itself that names it, where that tells it from its
    /// siblings.
    pub(crate) code: Option<String>,
}

/// One object of an attribute: its id, its path with its name, and its occurrences.
pub(super) struct ContainedObject {
    pub(super) id: String,
    pub(super) path: String,
    pub(super) occurrences: (i32, i32),
    pub(super) place: Place,
    pub(super) name: Option<FixedName>,
    /// Every name the template admits, none where the name is free.
    pub(super) names: Vec<FixedName>,
}

/// The objects of one attribute by their path, of `objects`. `least` joins the lower
/// bounds of two at one path of a container; the upper ones are added.
pub(super) fn shared_ids(
    objects: Vec<ContainedObject>,
    least: fn(i32, i32) -> i32,
) -> Vec<WebTemplateSharedId> {
    let mut times: HashMap<String, usize> = HashMap::new();
    for object in &objects {
        *times.entry(object.id.clone()).or_default() += 1;
    }
    let mut out: IndexMap<String, WebTemplateSharedId> = IndexMap::new();
    for object in objects.into_iter().filter(|object| !object.id.is_empty()) {
        let ContainedObject {
            id,
            path,
            occurrences,
            place,
            name,
            names,
        } = object;
        if let Some(held) = out.get_mut(&path) {
            let (own, other) = (held.occurrences, occurrences);
            let most = if own.1 == -1 || other.1 == -1 {
                -1
            } else {
                own.1.saturating_add(other.1)
            };
            held.occurrences = (least(own.0, other.0), most);
            held.several = place == Place::Container;
            // No path tells them apart, so a name of either is taken, and any where one is free.
            if names.is_empty() {
                held.names.clear();
            } else if !held.names.is_empty() {
                held.names.extend(names);
            }
        } else {
            let beside = times.get(&id).is_some_and(|times| *times > 1);
            let shared = WebTemplateSharedId {
                id,
                path: path.clone(),
                occurrences,
                several: false,
                place,
                beside,
                name,
                names,
            };
            out.insert(path, shared);
        }
    }
    let mut named: HashMap<(String, Option<String>), usize> = HashMap::new();
    for object in out.values() {
        if let Some(name) = &object.name {
            let named = named.entry((object.id.clone(), name.code.clone()));
            *named.or_default() += 1;
        }
    }
    let mut out: Vec<_> = out.into_values().collect();
    for object in &mut out {
        if let Some(name) = object.name.as_mut()
            && named.get(&(object.id.clone(), name.code.clone())) > Some(&1)
        {
            name.code = None;
        }
    }
    out
}

impl WebTemplateSharedId {
    /// Whether they stand in the container `closed` beside an open slot that takes
    /// their id as well.
    fn beside_slot(&self, closed: &WebTemplateClosedAttribute) -> bool {
        let below = self.path.strip_prefix(closed.path.as_str());
        self.place == Place::Container
            && below.is_some_and(|step| step.starts_with('['))
            && closed.slot_takes(&self.id)
    }
}

/// The objects of one id under one attribute whose names are all of a closed list.
#[derive(Debug, Clone)]
pub(crate) struct ClosedNames {
    /// The absolute path of the attribute.
    pub(crate) attribute: String,
    pub(crate) id: String,
    pub(crate) names: Vec<FixedName>,
}

/// The names of the objects of each id under the attributes `closed`, where no object of the
/// id has a free name and no open slot takes it. Two containers folded under one path give
/// each name once.
pub(super) fn closed_names(
    objects: &[WebTemplateSharedId],
    closed: &[WebTemplateClosedAttribute],
) -> Vec<ClosedNames> {
    let mut of_an_id: IndexMap<(&str, &str), Vec<&WebTemplateSharedId>> = IndexMap::new();
    for object in objects {
        // The path of an attribute further up is followed by a step too, so the longest is its own.
        let attribute = closed
            .iter()
            .map(|closed| closed.path.as_str())
            .filter(|path| {
                let below = object.path.strip_prefix(path);
                below.is_some_and(|step| step.starts_with('['))
            })
            .max_by_key(|path| path.len());
        if let Some(attribute) = attribute {
            let key = (attribute, object.id.as_str());
            of_an_id.entry(key).or_default().push(object);
        }
    }
    let slot_takes = |attribute: &str, id: &str| {
        let mut here = closed.iter().filter(|closed| closed.path == attribute);
        here.any(|closed| closed.slot_takes(id))
    };
    of_an_id
        .into_iter()
        .filter(|((attribute, id), objects)| {
            objects.iter().all(|object| !object.names.is_empty()) && !slot_takes(attribute, id)
        })
        .map(|((attribute, id), objects)| {
            let names = objects.into_iter().flat_map(|object| &object.names);
            ClosedNames {
                attribute: attribute.to_owned(),
                id: id.to_owned(),
                names: each_once(names),
            }
        })
        .collect()
}

/// `names` with each text once. A term that several texts share tells none of them, so none
/// of them keeps it.
fn each_once<'a>(names: impl Iterator<Item = &'a FixedName>) -> Vec<FixedName> {
    let mut once: IndexMap<&str, Option<&str>> = IndexMap::new();
    let mut terms: BTreeMap<&str, usize> = BTreeMap::new();
    for name in names {
        if let indexmap::map::Entry::Vacant(new) = once.entry(name.text.as_str()) {
            new.insert(name.code.as_deref());
            if let Some(code) = &name.code {
                *terms.entry(code).or_default() += 1;
            }
        }
    }
    let own = |code: &&str| terms.get(code) == Some(&1);
    once.into_iter()
        .map(|(text, code)| FixedName {
            text: text.to_owned(),
            code: code.filter(own).map(str::to_owned),
        })
        .collect()
}

impl WebTemplateClosedAttribute {
    /// How many instances of the archetype `id` stand for its objects here,
    /// whatever they are named: every one without an open slot that takes `id`
    /// too, and beside one as many as the template demands of them in `shared`. One
    /// more may be the filler of the slot (AOM 1.4 `c_attribute.adoc`).
    pub(crate) fn under_any_name(&self, id: &str, shared: &[WebTemplateSharedId]) -> usize {
        if !self.slot_takes(id) {
            return usize::MAX;
        }
        shared
            .iter()
            .filter(|object| object.id == id && object.beside_slot(self))
            .map(|object| usize::try_from(object.occurrences.0).unwrap_or(0))
            .min()
            .unwrap_or(0)
    }
}

/// What the objects of one archetype take of its instances in a container, beside an
/// open slot that takes the others.
#[derive(Debug, Clone)]
pub(crate) struct SlotShare {
    /// The archetype id.
    pub(crate) id: String,
    /// The slots that take it, by their index in [`WebTemplateClosedAttribute::slots`].
    pub(crate) slots: Vec<usize>,
    /// How many instances the template demands of the objects.
    pub(crate) least: usize,
    /// How many they take at most; `None` for no upper limit.
    pub(crate) most: Option<usize>,
}

impl WebTemplateClosedAttribute {
    /// The share of each archetype the attribute constrains beside an open slot that
    /// takes it too, with the bounds of its objects in `shared`, the one with the fewest
    /// such slots first; none in an attribute of one value, whose objects are
    /// alternatives.
    pub(crate) fn slot_shares(&self, shared: &[WebTemplateSharedId]) -> Vec<SlotShare> {
        let mut taken: Vec<SlotShare> = Vec::new();
        for (id, rm_type) in self.allowed_ids.iter().zip(&self.allowed_rm_types) {
            if !self.slot_takes(id) {
                continue;
            }
            let objects = || {
                let beside = |object: &&WebTemplateSharedId| object.beside_slot(self);
                shared
                    .iter()
                    .filter(beside)
                    .filter(|object| object.id == *id)
            };
            if objects().next().is_none() || taken.iter().any(|share| share.id == *id) {
                continue;
            }
            let least = objects().map(|object| usize::try_from(object.occurrences.0).unwrap_or(0));
            // `-1`, no upper limit, is no `usize`.
            let most = objects().map(|object| usize::try_from(object.occurrences.1).ok());
            let slots = self.slots.iter().enumerate();
            let slots = slots.filter(|(_, slot)| slot.admits(rm_type, id));
            taken.push(SlotShare {
                id: id.clone(),
                slots: slots.map(|(at, _)| at).collect(),
                least: least.sum(),
                most: most.sum(),
            });
        }
        taken.sort_by_key(|share| share.slots.len());
        taken
    }
}

/// Keeps of `objects` those that share their id in their container with another
/// object or an open slot of `closed`, one that has the path of several in another
/// container, whose bounds then hold for both, and an alternative with a lower limit, which
/// does not hold for it.
pub(super) fn keep_shared(
    objects: &mut Vec<WebTemplateSharedId>,
    closed: &[WebTemplateClosedAttribute],
) {
    let several: BTreeSet<String> = objects
        .iter()
        .filter(|object| object.several)
        .map(|object| object.path.clone())
        .collect();
    objects.retain(|object| {
        object.beside
            || (object.place == Place::Alternative && object.occurrences.0 > 0)
            || several.contains(&object.path)
            || closed.iter().any(|closed| object.beside_slot(closed))
    });
}

/// The language whose slot semantics decide a [`WebTemplateArchetypeSlot`]:
/// the one of the operational template it was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotSemantics {
    /// ADL 1.4, an OPT 1.4: each list binds ([`adl14_slot::admits`]).
    Adl14,
    /// ADL 2, an OPT2: a lone list is a recommendation
    /// ([`openehr_its::adl2_slot::admits`]). An ADL 1.4 constituent's lone list
    /// enters an OPT2 already bound in the ADL 2 hard form.
    Adl2,
}

/// An open `ARCHETYPE_SLOT` constraint (AOM 1.4 `ARCHETYPE_SLOT`); `max == -1` is
/// unbounded.
#[derive(Debug, Clone)]
pub struct WebTemplateArchetypeSlot {
    /// The RM type a slot filler must conform to.
    pub rm_type: String,
    /// The minimum number of permitted fillers.
    pub min: i32,
    /// The maximum number of permitted fillers; `-1` means unbounded.
    pub max: i32,
    /// The `includes` assertions, read by the rule of [`Self::semantics`].
    pub includes: Vec<SlotAssertion>,
    /// The `excludes` assertions, read by the rule of [`Self::semantics`].
    pub excludes: Vec<SlotAssertion>,
    /// The rule the lists are read by.
    pub semantics: SlotSemantics,
}

/// One `includes` or `excludes` assertion of an `ARCHETYPE_SLOT`, in the form
/// the validator evaluates it against a filler's archetype id.
///
/// ADL 1.4 `master05-cadl.adoc` §Defining Slots on the basis of Archetype
/// Identifiers and Concepts constrains `archetype_id` by a regex, or by a full
/// identifier "with no wildcards"; AOM2 `C_STRING.constraint` holds delimited
/// regexes and literal strings (`AOM2/master04.5` §`C_STRING`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotAssertion {
    /// `archetype_id/value matches {/pattern/}`: a regex over the whole id.
    Pattern(String),
    /// `archetype_id/value matches {"id", …}`: the listed ids, matched exactly.
    Ids(Vec<String>),
    /// An assertion of any other form, with its `string_expression` when the
    /// template carries one; the slot fails closed on it.
    Unsupported(Option<String>),
}

impl SlotAssertion {
    /// Whether the assertion matches `archetype_id`; `None` when it cannot be
    /// evaluated.
    fn matches(&self, archetype_id: &str) -> Option<bool> {
        match self {
            Self::Pattern(pattern) => pattern_matches(pattern, archetype_id),
            Self::Ids(ids) => Some(ids.iter().any(|id| id == archetype_id)),
            Self::Unsupported(_) => None,
        }
    }

    /// How the assertion reads against `archetype_id`.
    fn read(&self, archetype_id: &str) -> AssertionMatch {
        AssertionMatch {
            open: matches!(self, Self::Pattern(pattern) if adl14_slot::open_pattern(pattern)),
            matched: self.matches(archetype_id),
        }
    }
}

impl WebTemplateArchetypeSlot {
    /// Returns whether the slot admits a filler of RM type `rm_type` whose
    /// archetype id is `archetype_id` (AOM 1.4 and AOM2 `ARCHETYPE_SLOT`).
    ///
    /// Patterns are anchored at both ends and listed ids match exactly; the
    /// lists decide by the rule of [`Self::semantics`]: [`adl14_slot::admits`],
    /// the one 1.4 rule the OPT 1.4 writer applies too, or
    /// [`openehr_its::adl2_slot::admits`]. A slot [`Self::defect`] reports fails
    /// closed.
    #[must_use]
    pub fn admits(&self, rm_type: &str, archetype_id: &str) -> bool {
        if !rm_type_is_known(&self.rm_type) || !subtype::conforms(rm_type, &self.rm_type) {
            return false;
        }
        let read = |assertions: &[SlotAssertion]| {
            assertions
                .iter()
                .map(|assertion| assertion.read(archetype_id))
                .collect::<Vec<_>>()
        };
        let (includes, excludes) = (read(&self.includes), read(&self.excludes));
        match self.semantics {
            SlotSemantics::Adl14 => adl14_slot::admits(&includes, &excludes),
            SlotSemantics::Adl2 => openehr_its::adl2_slot::admits(&includes, &excludes),
        }
    }

    /// Returns the first defect that keeps the slot from being evaluated: a
    /// `rm_type` the RM does not define, an include or exclude pattern
    /// neither `regex` nor `fancy-regex` compiles, or an assertion of a form
    /// the validator does not evaluate.
    #[must_use]
    pub fn defect(&self) -> Option<SlotDefect> {
        self.defect_beside(&mut BTreeSet::new())
    }

    /// [`Self::defect`] where the patterns of `read` are known to compile; adds its own.
    fn defect_beside<'a>(&'a self, read: &mut BTreeSet<&'a str>) -> Option<SlotDefect> {
        if !rm_type_is_known(&self.rm_type) {
            return Some(SlotDefect::UnknownRmType(self.rm_type.clone()));
        }
        self.includes
            .iter()
            .chain(&self.excludes)
            .find_map(|assertion| match assertion {
                SlotAssertion::Pattern(pattern) if !reads(pattern, read) => {
                    Some(SlotDefect::UnreadablePattern(pattern.clone()))
                }
                SlotAssertion::Unsupported(text) => {
                    Some(SlotDefect::UnsupportedAssertion(text.clone()))
                }
                SlotAssertion::Pattern(_) | SlotAssertion::Ids(_) => None,
            })
    }
}

/// Why an `ARCHETYPE_SLOT` cannot be evaluated.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SlotDefect {
    /// The slot's `rm_type` is no class of the RM (an empty one included).
    #[error("the slot type {0:?} is no class of the reference model")]
    UnknownRmType(String),
    /// An include or exclude pattern neither regex engine compiles.
    #[error("the archetype-id pattern {0:?} compiles in no regex engine")]
    UnreadablePattern(String),
    /// An include or exclude assertion is no archetype-id match, with its
    /// `string_expression` when the template carries one.
    #[error("the slot assertion {} is no archetype-id match", .0.as_deref().map_or_else(|| "with no string form".to_owned(), |text| format!("{text:?}")))]
    UnsupportedAssertion(Option<String>),
}

/// Refuses a Web Template holding a constraint no engine can evaluate: a slot
/// [`WebTemplateArchetypeSlot::defect`] reports, or an uncompilable `C_STRING`
/// pattern.
pub(crate) fn check_evaluable(
    tree: &super::model::WebTemplateNode,
) -> Result<(), crate::flat::error::FlatError> {
    let mut stack = vec![tree];
    let mut read = BTreeSet::new();
    while let Some(node) = stack.pop() {
        for attribute in &node.closed_attributes {
            if let Some(defect) = attribute
                .slots
                .iter()
                .find_map(|slot| slot.defect_beside(&mut read))
            {
                return Err(crate::flat::error::FlatError::UnevaluableSlot {
                    path: attribute.path.clone(),
                    defect,
                });
            }
        }
        let unreadable = node
            .inputs
            .iter()
            .filter(|input| {
                use super::model::WebTemplateInputType::{CodedText, Text};
                matches!(input.input_type, Text | CodedText)
            })
            .filter_map(|input| input.validation.as_ref()?.pattern.as_ref())
            .find(|pattern| !reads(pattern, &mut read));
        if let Some(pattern) = unreadable {
            return Err(crate::flat::error::FlatError::UnevaluablePattern {
                path: node.aql_path.clone(),
                pattern: pattern.clone(),
            });
        }
        stack.extend(node.children.iter().chain(&node.alternatives));
    }
    Ok(())
}

/// Whether `rm_type` names a class of the RM, generic parameters ignored.
fn rm_type_is_known(rm_type: &str) -> bool {
    openehr_rm::v1_2::model::class(subtype::base(rm_type)).is_some()
}

/// An archetype regex (a slot pattern or a `C_STRING` pattern) compiled, anchored at both ends, by `regex` or else by
/// `fancy-regex` (the ADL regex dialect is a subset of Perl, ADL 1.4
/// `master05-cadl.adoc` §Regular Expression); `None` when neither compiles it.
enum Compiled {
    Plain(regex::Regex),
    Fancy(fancy_regex::Regex),
}

/// Whether `pattern` compiles, tried once for all it is met at: `read` holds those that do.
fn reads<'a>(pattern: &'a str, read: &mut BTreeSet<&'a str>) -> bool {
    read.contains(pattern) || (compile(pattern).is_some() && read.insert(pattern))
}

/// The regex of `pattern` without the delimiters around it, slashes or carets (ADL 1.4
/// `master05-cadl.adoc` §Regular Expression).
pub(crate) fn pattern_body(pattern: &str) -> &str {
    let within = |mark: char| pattern.strip_prefix(mark)?.strip_suffix(mark);
    within('/').or_else(|| within('^')).unwrap_or(pattern)
}

fn compile(pattern: &str) -> Option<Compiled> {
    let anchored = format!("^(?:{})$", pattern_body(pattern));
    regex::Regex::new(&anchored)
        .map(Compiled::Plain)
        .ok()
        .or_else(|| {
            // NOTE: ADL 1.4 `master05-cadl.adoc` §Regular Expression: a Perl pattern `regex` refuses goes to PCRE.
            fancy_regex::Regex::new(&anchored).map(Compiled::Fancy).ok()
        })
}

/// Whether `pattern` matches the whole of a value, for many values: compiled once. A pattern
/// that cannot be evaluated matches none.
pub(crate) fn matcher(pattern: &str) -> impl Fn(&str) -> bool {
    let compiled = compile(pattern);
    move |value| match &compiled {
        Some(Compiled::Plain(re)) => re.is_match(value),
        Some(Compiled::Fancy(re)) => re.is_match(value).unwrap_or(false),
        None => false,
    }
}

/// Whether `pattern` matches the whole of `value`; `None` when the pattern
/// cannot be evaluated.
pub(crate) fn pattern_matches(pattern: &str, value: &str) -> Option<bool> {
    match compile(pattern)? {
        Compiled::Plain(re) => Some(re.is_match(value)),
        Compiled::Fancy(re) => re.is_match(value).ok(),
    }
}
