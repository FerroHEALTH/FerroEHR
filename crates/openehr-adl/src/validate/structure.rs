// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Basic-integrity structure: the definition-tree walk and the rules decidable
//! from the archetype's own constraint structure (`AOM2/master04.5` §Validity
//! Rules; `master08-validation.adoc` §Phase 1; VCOC from
//! `ADL1.4/master05-cadl.adoc` §Occurrences).

use std::collections::{BTreeSet, HashMap};

use openehr_am::v2_4::aom2::constraint_model::archetype_slot::ArchetypeSlot;
use openehr_am::v2_4::aom2::constraint_model::c_attribute::CAttribute;
use openehr_am::v2_4::aom2::constraint_model::c_attribute_tuple::CAttributeTuple;
use openehr_am::v2_4::aom2::constraint_model::c_complex_object::CComplexObject;
use openehr_am::v2_4::aom2::constraint_model::c_object::CObject;
use openehr_am::v2_4::beom::core::assertion::Assertion;
use openehr_base::prelude::Interval;
use openehr_base::prelude::MultiplicityInterval;

use super::catalogue::ValidationCode;
use super::conformance::effective_occurrences_adl14;
use super::{ValidationIssue, push_issue};
use crate::aom::access::{
    aom_type, child_occurrences, complex_attributes, object_node_id, object_rm_type,
};
use crate::aom::interval::finite_upper;
use crate::artefact::ArchetypeView;
use crate::hrid::is_archetype_id;
use crate::odin::is_delimited_regex;
use crate::parse::Dialect;
use crate::paths::child_path;
use crate::source::ArtefactKind;
use openehr_am::v2_4::aom2::definitions::adl_code_definitions::AdlCodeDefinitionsData;

/// raises issues; the terminology checks re-derive code usage in a second pass
/// (`collect_usage_at`), so no code sets are accumulated here.
struct StructureScan<'a> {
    v: &'a ArchetypeView<'a>,
    dialect: Dialect,
    issues: Vec<ValidationIssue>,
    /// node id → the path and the type it was first seen with (VCOSU).
    seen_node_ids: HashMap<String, (String, String)>,
}

pub(super) fn check_structure(
    v: &ArchetypeView<'_>,
    dialect: Dialect,
    issues: &mut Vec<ValidationIssue>,
) {
    let mut scan = StructureScan {
        v,
        dialect,
        issues: Vec::new(),
        seen_node_ids: HashMap::new(),
    };
    let root = CObject::CComplexObject(v.definition.clone());
    // The root object always requires a node id (the concept code, `at0000`/
    // `id1`); child requirement is decided per owning attribute in
    // [`StructureScan::walk_attribute`].
    scan.walk_object("", &root, true);
    issues.append(&mut scan.issues);
}

impl StructureScan<'_> {
    fn walk_object(&mut self, path: &str, obj: &CObject, require_node_id: bool) {
        let nid = object_node_id(obj);
        let is_identified = !aom_type(obj).is_primitive();

        // VCOID: every non-primitive object node must have a node id
        // (master04.5 §`C_OBJECT`), relaxed under ADL 1.4 to the AOM 1.4 rule
        // (AOM1.4 master04 §Node_id and Paths). A 1.4 `use_node` is a reference,
        // not a node definition, so it is exempt in that dialect.
        let is_proxy_ref =
            self.dialect == Dialect::Adl14 && matches!(obj, CObject::CComplexObjectProxy(_));
        if is_identified && nid.is_empty() && require_node_id && !is_proxy_ref {
            push_issue(
                &mut self.issues,
                ValidationCode::Vcoid,
                "object node has no node identifier",
                path,
            );
        }
        // VCOSU: object node ids must be unique within the archetype (master04.5
        // §`C_OBJECT`); synthetic primitive ids are exempt. A specialised
        // archetype defers it to [`super::flat`], and the 1.4 dialect gets the
        // sibling-scoped check instead (AOM1.4 master04 §Node_id and Paths).
        if is_identified
            && !nid.is_empty()
            && self.v.is_own_flat_form()
            && self.dialect == Dialect::Adl2
        {
            match self.seen_node_ids.get(nid) {
                Some((first, rm_type)) => {
                    if !self.may_be_inlined_copy(first, rm_type, path, obj) {
                        let dup = format!("node id {nid:?} is not unique (also at {first})");
                        push_issue(&mut self.issues, ValidationCode::Vcosu, dup, path);
                    }
                }
                None => {
                    let seen = (path.to_owned(), object_rm_type(obj).to_owned());
                    self.seen_node_ids.insert(nid.to_owned(), seen);
                }
            }
        }
        // VCOSU holds within one archetype: below a nested archetype root the
        // ids are the included archetype's own (see [`super::scope`]).
        let outer_ids = super::scope::archetype_root(obj)
            .filter(|_| !path.is_empty())
            .map(|_| std::mem::take(&mut self.seen_node_ids));

        match obj {
            CObject::CComplexObject(cco) => self.walk_complex(path, cco),
            CObject::ArchetypeSlot(slot) => self.check_slot(path, slot),
            CObject::CTerminologyCode(tc) => {
                // VATCV applies to ADL2 codes only; 1.4 constraints are judged by
                // definedness (ADL1.4 master08 §Local Constraint Codes).
                if self.dialect == Dialect::Adl2 {
                    self.check_terminology_code_form(path, &tc.constraint);
                }
            }
            CObject::CBoolean(_)
            | CObject::CInteger(_)
            | CObject::CReal(_)
            | CObject::CDate(_)
            | CObject::CTime(_)
            | CObject::CDateTime(_)
            | CObject::CDuration(_) => self.check_primitive_assumed(path, obj),
            // NOTE: VUNP (`C_COMPLEX_OBJECT_PROXY` target-path validity) is a
            // flat-form (phase-3) check, so it runs in [`super::flat`]
            // (`master08` §Phase 3; `master04.5` VUNP), not in the phase-1 walk.
            CObject::CComplexObjectProxy(_) => {}
            CObject::CString(s) => {
                self.check_string_constraint(path, s.constraint.as_deref().unwrap_or_default());
                self.check_primitive_assumed(path, obj);
            }
        }
        if let Some(outer_ids) = outer_ids {
            self.seen_node_ids = outer_ids;
        }
    }

    fn walk_complex(&mut self, path: &str, cco: &CComplexObject) {
        // VARXNC / VARXAV / VARXTV (master08 §Phase 1 §Various Structure Validation).
        if let CComplexObject::CArchetypeRoot(r) = cco {
            self.check_archetype_root(path, r);
        }

        // VCATU (master04.5 §`C_COMPLEX_OBJECT`): a differential attribute is
        // identified by its whole path (ADL2 master09.02 §Differential Paths).
        let mut seen_attrs = BTreeSet::new();
        for attr in complex_attributes(cco) {
            let key = (
                attr.differential_path.as_deref(),
                attr.rm_attribute_name.as_str(),
            );
            if !seen_attrs.insert(key) {
                push_issue(
                    &mut self.issues,
                    ValidationCode::Vcatu,
                    format!(
                        "attribute {:?} is defined more than once",
                        attr.differential_path
                            .as_deref()
                            .unwrap_or(&attr.rm_attribute_name)
                    ),
                    path,
                );
            }
        }

        for attr in complex_attributes(cco) {
            if self.dialect == Dialect::Adl14 {
                self.check_sibling_node_ids(path, attr);
            }
            self.walk_attribute(path, attr);
        }
    }

    /// VARXNC / VARXAV / VARXTV: `C_ARCHETYPE_ROOT` validity (master08 §Phase 1
    /// §Various Structure Validation).
    ///
    /// NOTE: VARXR needs the supplier repository, so it runs in [`super::slots`]
    /// (`master08` §Phase 2).
    fn check_archetype_root(
        &mut self,
        path: &str,
        r: &openehr_am::v2_4::aom2::constraint_model::c_archetype_root::CArchetypeRoot,
    ) {
        if r.node_id.is_empty() {
            push_issue(
                &mut self.issues,
                ValidationCode::Varxnc,
                "C_ARCHETYPE_ROOT has no node id",
                path,
            );
        }
        if r.rm_type_name.is_empty() {
            push_issue(
                &mut self.issues,
                ValidationCode::Varxtv,
                "C_ARCHETYPE_ROOT has no RM type",
                path,
            );
        }
        if !r.archetype_ref.is_empty() && !is_archetype_id(&r.archetype_ref) {
            push_issue(
                &mut self.issues,
                ValidationCode::Varxav,
                format!(
                    "C_ARCHETYPE_ROOT reference {:?} is not a valid archetype id",
                    r.archetype_ref
                ),
                path,
            );
        }
    }

    /// VCOSU in the 1.4 dialect: node ids are sibling-unique (AOM1.4 master04
    /// §`Node_id` and Paths).
    fn check_sibling_node_ids(&mut self, path: &str, attr: &CAttribute) {
        let mut sibling_ids: BTreeSet<&str> = BTreeSet::new();
        for child in attr.children.iter().flatten() {
            let cid = object_node_id(child);
            if !cid.is_empty()
                && (AdlCodeDefinitionsData::is_id_code(cid)
                    || AdlCodeDefinitionsData::is_at_code(cid))
                && !sibling_ids.insert(cid)
            {
                let cpath = child_path(&format!("{path}/{}", attr.rm_attribute_name), cid);
                push_issue(
                    &mut self.issues,
                    ValidationCode::Vcosu,
                    format!("node id {cid:?} is not unique among siblings"),
                    &cpath,
                );
            }
        }
    }

    /// Whether the object at `path` may be the second of two copies of one
    /// structure, whose first stands at `first` with the type `rm_type`.
    ///
    /// NOTE: OPT2 master03-opt_raw §Flattening: a `use_node` reference is "replaced by an
    /// inline copy of the target structure", so an operational template repeats the ids below it.
    /// A copy has the type of the first, and is neither its sibling nor inside it.
    fn may_be_inlined_copy(&self, first: &str, rm_type: &str, path: &str, obj: &CObject) -> bool {
        let owner = |at: &str| at.rsplit_once('[').map(|(owner, _)| owner.to_owned());
        self.v.kind == ArtefactKind::OperationalTemplate
            && object_rm_type(obj) == rm_type
            && owner(first) != owner(path)
            && !path.starts_with(&format!("{first}/"))
    }

    fn walk_attribute(&mut self, parent_path: &str, attr: &CAttribute) {
        let attr_path = format!("{parent_path}/{}", attr.rm_attribute_name);

        // VDIFV: a differential path is only valid in a specialised archetype
        // (master04.5 §`C_ATTRIBUTE`).
        if attr.differential_path.is_some() && self.v.is_own_flat_form() {
            push_issue(
                &mut self.issues,
                ValidationCode::Vdifv,
                "differential path in an archetype that states its own flat form",
                &attr_path,
            );
        }

        // VACMCU/WACMCL against the stated cardinality, for an own-flat-form archetype
        // (master04.5 §`C_ATTRIBUTE`); VACSO runs in [`super::rm`].
        if self.v.is_own_flat_form() && attr.is_multiple {
            self.check_container_cardinality(&attr_path, attr);
        }

        // VCOC, the ADL 1.4 rule, for an own-flat-form archetype.
        if self.dialect == Dialect::Adl14 && !self.v.is_specialised() {
            self.check_vcoc(&attr_path, attr);
        }

        // NOTE: AOM 1.4 master04 §Node_id and Paths and ADL 1.4 master05
        // §Object Node Identification require an id only on a container child with siblings.
        let require_child_node_id = match self.dialect {
            Dialect::Adl2 => true,
            Dialect::Adl14 => attr.is_multiple && attr.children.iter().flatten().nth(1).is_some(),
        };
        for child in attr.children.iter().flatten() {
            let cpath = child_path(&attr_path, object_node_id(child));
            self.walk_object(&cpath, child, require_child_node_id);
        }
    }

    /// VACMCU (error) + WACMCL (warning): container cardinality vs child
    /// occurrences (master04.5 §`C_ATTRIBUTE`).
    fn check_container_cardinality(&mut self, attr_path: &str, attr: &CAttribute) {
        let Some(card) = attr.cardinality.as_ref() else {
            return;
        };
        let Some(card_upper) = finite_upper(&card.interval) else {
            return; // open cardinality upper — nothing to bound
        };
        let mut sum_lower = 0i64;
        for child in attr.children.iter().flatten() {
            let Some(occ) = child_occurrences(child) else {
                continue;
            };
            // VACMCU: a finite child occurrences upper must be <= cardinality upper.
            if let Some(u) = finite_upper(occ)
                && i64::from(u) > i64::from(card_upper)
            {
                push_issue(
                    &mut self.issues,
                    ValidationCode::Vacmcu,
                    format!(
                        "child occurrences upper {u} exceeds the cardinality upper {card_upper}"
                    ),
                    attr_path,
                );
            }
            sum_lower += i64::from(occurrences_lower(occ));
        }
        // WACMCL: the sum of child occurrences lowers should be below the
        // cardinality upper (advisory warning).
        if sum_lower > i64::from(card_upper) {
            push_issue(
                &mut self.issues,
                ValidationCode::Wacmcl,
                format!(
                    "sum of child occurrences lowers {sum_lower} exceeds the cardinality upper {card_upper}"
                ),
                attr_path,
            );
        }
    }

    /// VCOC (ADL 1.4): the sum of the children's occurrences must lie inside the
    /// cardinality (`ADL1.4/master05-cadl.adoc` §Occurrences L321-324), over
    /// [`effective_occurrences_adl14`].
    ///
    /// NOTE: the sum-lower half is not raised, matching AOM2's WACMCL warning
    /// (`AOM2/master04.5` §Validity Rules: `C_ATTRIBUTE`).
    fn check_vcoc(&mut self, attr_path: &str, attr: &CAttribute) {
        let Some(card) = attr.cardinality.as_ref() else {
            return; // no cardinality ⇒ not a container ⇒ VCOC does not apply.
        };
        if attr.children.as_ref().is_none_or(Vec::is_empty) {
            return;
        }
        let card_lower = occurrences_lower(&card.interval);
        let card_upper = finite_upper(&card.interval);

        // Σ of the children's effective occurrences maxima; `None` = unbounded
        // (any child with an open upper makes the sum open).
        let mut sum_upper: Option<i64> = Some(0);
        for child in attr.children.iter().flatten() {
            let occ = effective_occurrences_adl14(self.v.definition, child);
            match (sum_upper, occ.upper) {
                (Some(sum), Some(u)) => sum_upper = Some(sum + i64::from(u)),
                (_, None) => sum_upper = None,
                (None, _) => {}
            }
        }
        let Some(sum_upper) = sum_upper else {
            return; // an unbounded sum is inside any cardinality with an open upper
        };

        if let Some(cu) = card_upper
            && sum_upper > i64::from(cu)
        {
            push_issue(
                &mut self.issues,
                ValidationCode::Vcoc,
                format!(
                    "the sum of the children's occurrences maxima ({sum_upper}) is outside the \
                     cardinality {card_lower}..{cu}"
                ),
                attr_path,
            );
        }
        if sum_upper < i64::from(card_lower) {
            push_issue(
                &mut self.issues,
                ValidationCode::Vcoc,
                format!(
                    "the sum of the children's occurrences maxima ({sum_upper}) cannot reach the \
                     cardinality lower bound ({card_lower})"
                ),
                attr_path,
            );
        }
    }

    fn check_slot(&mut self, path: &str, slot: &ArchetypeSlot) {
        // VDSEV / VDSIV (master04.5 §`ARCHETYPE_SLOT`), the spec's if/elseif chain.
        //
        // NOTE: a real slot always has an `include`, so every inconsistency reports as
        // VDSEV.
        let inc_empty = slot.includes.as_ref().is_none_or(Vec::is_empty);
        let exc_empty = slot.excludes.as_ref().is_none_or(Vec::is_empty);
        let inc_any = !inc_empty && slot.includes.iter().flatten().all(is_any_assertion);
        let exc_any = !exc_empty && slot.excludes.iter().flatten().all(is_any_assertion);

        // Only the include-side branches are reachable (NOTE above), so every
        // violation reports as VDSEV.
        if !inc_empty {
            let contradictory = if inc_any {
                exc_non_any_and_any(exc_empty, exc_any)
            } else {
                !(exc_empty || exc_any)
            };
            if contradictory {
                push_issue(
                    &mut self.issues,
                    ValidationCode::Vdsev,
                    "slot 'include' and 'exclude' constraints are contradictory",
                    path,
                );
            }
        }

        // VDFAI: archetype ids in slot assertions must be valid (master04.5
        // §`ARCHETYPE_SLOT`).
        for a in slot
            .includes
            .iter()
            .flatten()
            .chain(slot.excludes.iter().flatten())
        {
            for id in assertion_archetype_ids(a) {
                if !is_archetype_id(&id) {
                    push_issue(
                        &mut self.issues,
                        ValidationCode::Vdfai,
                        format!("slot assertion references an invalid archetype id {id:?}"),
                        path,
                    );
                }
            }
        }
    }

    /// VATCV: a terminology constraint code must be a well-formed code
    /// (master08 §Code Validation; NOTE-flagged, no full vendored text). The
    /// definedness / value-set / assumed-value checks run in the gated
    /// terminology pass ([`check_terminology`](super::terminology::check_terminology)).
    fn check_terminology_code_form(&mut self, path: &str, constraint: &str) {
        // Strip an optional operational `@terminology` binding suffix.
        let code = constraint.split('@').next().unwrap_or(constraint).trim();
        if !code.is_empty() && !AdlCodeDefinitionsData::is_valid_code(code) {
            push_issue(
                &mut self.issues,
                ValidationCode::Vatcv,
                format!("terminology constraint code {code:?} is not a valid code"),
                path,
            );
        }
    }

    /// `C_STRING.constraint` is a list of fixed strings or one delimited regex
    /// (`ADL2/master04.5-cadl_primitive_types.adoc` §Constraints on String).
    fn check_string_constraint(&mut self, path: &str, constraint: &[String]) {
        let regexes = constraint.iter().filter(|c| is_delimited_regex(c)).count();
        if regexes == 0 || constraint.len() == 1 {
            return;
        }
        let message = if regexes == constraint.len() {
            "string constraint carries more than one regular expression"
        } else {
            "string constraint mixes fixed Strings with a regular expression"
        };
        // NOTE: `AOM2/master08-validation.adoc` names no validity code for this
        // rule, so `C_STRING.constraint` is our own.
        push_issue(
            &mut self.issues,
            ValidationCode::CStringConstraint,
            message,
            path,
        );
    }

    /// Raise VOBAV at `path` with `msg`.
    fn vobav(&mut self, msg: &'static str, path: &str) {
        push_issue(&mut self.issues, ValidationCode::Vobav, msg, path);
    }

    /// VOBAV: a primitive assumed value must fall within its own constraint
    /// (master04.5 §`C_PRIMITIVE_OBJECT`, §`C_ORDERED`).
    fn check_primitive_assumed(&mut self, path: &str, obj: &CObject) {
        let violation = match obj {
            CObject::CBoolean(b) => b
                .assumed_value
                .is_some_and(|av| {
                    !b.constraint.as_ref().is_none_or(Vec::is_empty)
                        && !b.constraint.as_ref().is_some_and(|c| c.contains(&av))
                })
                .then_some("boolean assumed value is not in the constraint"),
            CObject::CInteger(i) => integer_assumed_violates(i)
                .then_some("integer assumed value is not within any constraint interval"),
            CObject::CReal(r) => r
                .assumed_value
                .is_some_and(|av| {
                    !r.constraint.as_ref().is_none_or(Vec::is_empty)
                        && !r.constraint.iter().flatten().any(|iv| iv.has(&av))
                })
                .then_some("real assumed value is not within any constraint interval"),
            CObject::CDate(d) => d
                .assumed_value
                .as_ref()
                .is_some_and(|av| {
                    temporal_assumed_violates(d.constraint.as_deref().unwrap_or_default(), av)
                })
                .then_some("date assumed value is not within any constraint interval"),
            CObject::CTime(t) => t
                .assumed_value
                .as_ref()
                .is_some_and(|av| {
                    temporal_assumed_violates(t.constraint.as_deref().unwrap_or_default(), av)
                })
                .then_some("time assumed value is not within any constraint interval"),
            CObject::CDateTime(dt) => dt
                .assumed_value
                .as_ref()
                .is_some_and(|av| {
                    temporal_assumed_violates(dt.constraint.as_deref().unwrap_or_default(), av)
                })
                .then_some("date/time assumed value is not within any constraint interval"),
            CObject::CDuration(du) => du
                .assumed_value
                .as_ref()
                .is_some_and(|av| {
                    temporal_assumed_violates(du.constraint.as_deref().unwrap_or_default(), av)
                })
                .then_some("duration assumed value is not within any constraint interval"),
            CObject::CString(s) => s
                .assumed_value
                .as_ref()
                .is_some_and(|av| {
                    !s.constraint.as_ref().is_none_or(Vec::is_empty)
                        && !s.constraint.iter().flatten().any(|c| c == av)
                })
                .then_some("string assumed value is not in the constraint list"),
            _ => None,
        };
        if let Some(msg) = violation {
            self.vobav(msg, path);
        }
    }
}

/// VOBAV for `C_INTEGER`: the generated model types the integer assumed value
/// as `f64`, so a valid assumed value is a whole number lying in some
/// constraint interval.
fn integer_assumed_violates(
    i: &openehr_am::v2_4::aom2::constraint_model::primitive::c_integer::CInteger,
) -> bool {
    let Some(av) = i.assumed_value else {
        return false;
    };
    if i.constraint.as_ref().is_none_or(Vec::is_empty) {
        return false;
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "guarded by fract()"
    )]
    let inside = av.fract() == 0.0 && i.constraint.iter().flatten().any(|iv| iv.has(&(av as i32)));
    !inside
}

/// VOBAV for an ordered temporal primitive: violated only when the assumed value
/// is definitely outside every interval.
fn temporal_assumed_violates<T: PartialOrd>(constraint: &[Interval<T>], av: &T) -> bool {
    !constraint.is_empty()
        && constraint
            .iter()
            .all(|iv| iv.has_definite(av) == Some(false))
}

// ── helpers ───────────────────────────────────────────────────────────────

pub(super) fn occurrences_lower(mi: &MultiplicityInterval) -> i32 {
    mi.lower.unwrap_or(0)
}

/// True if a slot assertion expresses "any archetype" (its regex constraint is
/// a match-anything pattern), for the include/exclude consistency table.
fn is_any_assertion(a: &Assertion) -> bool {
    // The regex the assertion's `matches` constrains; an "any" slot is `/.*/`
    // or `/.+/`.
    crate::rules::slot_assertion_regex(a).is_some_and(|regex| {
        let regex = regex.trim();
        regex == ".*" || regex == ".+"
    })
}

/// Helper for the VDSEV branch-1 condition `not (excludes empty or /= any)`.
fn exc_non_any_and_any(exc_empty: bool, exc_any: bool) -> bool {
    !exc_empty && exc_any
}

/// The archetype-id literals referenced by a slot assertion (read from its
/// expression tree — the constraint targets an id via a regex).
fn assertion_archetype_ids(a: &Assertion) -> Vec<String> {
    // VDFAI's subject is the archetype identifier (ADL1.4 master05 §Archetype
    // Slots); an assertion on another property yields none.
    let targets_archetype_id = crate::rules::slot_assertion_path(a)
        .is_some_and(|path| path.trim_start().starts_with("archetype_id"));
    if !targets_archetype_id {
        return Vec::new();
    }
    let Some(regex) = crate::rules::slot_assertion_regex(a) else {
        return Vec::new();
    };
    // A literal id regex contains no unescaped regex meta-characters beyond the
    // escaped `\.` dots.
    let literal = regex.replace("\\.", ".");
    if literal.is_empty() || literal.contains(['*', '+', '?', '(', ')', '[', ']', '|', '^', '$']) {
        Vec::new()
    } else {
        vec![literal]
    }
}

/// The second-order attribute tuples of a [`CComplexObject`] (either subtype).
pub(super) fn complex_attribute_tuples(cco: &CComplexObject) -> &[CAttributeTuple] {
    match cco {
        CComplexObject::CComplexObject(d) => d.attribute_tuples.as_deref().unwrap_or_default(),
        CComplexObject::CArchetypeRoot(r) => r.attribute_tuples.as_deref().unwrap_or_default(),
    }
}

#[cfg(test)]
mod temporal_vobav_tests {
    use openehr_base::prelude::{Interval, Iso8601Date, ProperInterval, ProperIntervalData};

    use super::temporal_assumed_violates;

    fn date(v: &str) -> Iso8601Date {
        Iso8601Date {
            value: v.to_owned(),
        }
    }

    /// A closed date interval `[lo, hi]`.
    fn date_interval(lo: &str, hi: &str) -> Interval<Iso8601Date> {
        Interval::ProperInterval(ProperInterval::ProperInterval(ProperIntervalData {
            lower: Some(date(lo)),
            upper: Some(date(hi)),
            lower_unbounded: false,
            upper_unbounded: false,
            lower_included: true,
            upper_included: true,
        }))
    }

    #[test]
    fn assumed_date_outside_the_interval_raises() {
        let constraint = vec![date_interval("2020-01-01", "2020-12-31")];
        // 2019-06-15 is definitely before the interval ⇒ VOBAV fires.
        assert!(temporal_assumed_violates(&constraint, &date("2019-06-15")));
    }

    #[test]
    fn assumed_date_inside_the_interval_does_not_raise() {
        let constraint = vec![date_interval("2020-01-01", "2020-12-31")];
        assert!(!temporal_assumed_violates(&constraint, &date("2020-06-15")));
    }

    #[test]
    fn incomparable_assumed_date_does_not_raise() {
        let constraint = vec![date_interval("2020-01-01", "2020-12-31")];
        // The partial year 2020 overlaps the interval — containment is
        // undecidable, so it must NOT raise (honest incomparability).
        assert!(!temporal_assumed_violates(&constraint, &date("2020")));
    }

    #[test]
    fn empty_constraint_admits_any_assumed_value() {
        assert!(!temporal_assumed_violates::<Iso8601Date>(
            &[],
            &date("2019-06-15")
        ));
    }
}
