// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one walk over the WHERE clause that finds the conjuncts a value index
//! serves (`super::anchor`), shared by the anchor builder and the flat FROM,
//! which decides by it whether to read each contained node inside its object
//! (#6263). No openEHR spec governs access paths: our own design.

use openehr_query::lexer::CompOp;

use crate::aql::ir::{self, Bind, Coercion, LeafPath, Operand, PathTarget, QueryDomain, TypedLit};

use super::Builder;
use super::anchor::{RangeEntry, Ranged, leaf_step, ranged, text_leaf};
use super::entry::ehr_type_indexed;
use super::grams::Arm;

/// A top-level conjunct of the WHERE clause an index serves
/// ([`Builder::anchorable`]).
pub(super) enum Anchorable<'q> {
    /// An equality or a `matches` of a text leaf with one of `texts`.
    Equality {
        leaf: &'q LeafPath,
        texts: Vec<&'q str>,
    },
    /// The range comparisons of one leaf and what each keeps.
    Range {
        leaf: &'q LeafPath,
        ranged: Ranged,
        bounds: Vec<Bound<'q>>,
    },
    /// An `EXISTS` of a path whose last node step binds only types
    /// `idx_node_hot_ehr_entry` holds, in a clinical statement that streams
    /// toward its LIMIT over the population.
    Exists { leaf: &'q LeafPath },
    /// A `LIKE` that names a part of a text, or an `OR` that holds one, each
    /// arm of which an index of the party store serves.
    Part { arms: Vec<Arm<'q>> },
}

/// The values one comparison of a range leaf keeps.
#[derive(Clone, Copy)]
pub(super) enum Bound<'q> {
    /// Those the operator relates to the bound.
    Compared(CompOp, &'q Operand),
    /// Those of a `matches` list, which is never empty.
    OneOf(&'q [Bind]),
}

impl<'a> Builder<'a> {
    /// Whether the WHERE clause has a conjunct a value index serves, which
    /// [`Builder::value_anchors`] makes an anchor of: the flat FROM then reads
    /// each contained node inside its object (`from::Builder::emit_rm`).
    ///
    /// With the contained node read inside its object, the anchor is the one
    /// entry from the population (#6243, #6263).
    pub(super) fn takes_anchor(&self) -> bool {
        self.ir
            .filter
            .as_ref()
            .is_some_and(|filter| !self.anchorable(filter).is_empty())
    }

    /// The top-level conjuncts of `filter` an index serves, in the order the
    /// statement takes them, with the comparisons of one leaf's ranges
    /// together: the one walk [`Builder::value_anchors`] builds its anchors
    /// from and [`Builder::takes_anchor`] decides by.
    pub(super) fn anchorable<'q>(&self, filter: &'q ir::Expr) -> Vec<Anchorable<'q>>
    where
        'a: 'q,
    {
        let mut found = Vec::new();
        let mut conjuncts = vec![filter];
        while let Some(expr) = conjuncts.pop() {
            match expr {
                ir::Expr::And(a, b) => {
                    conjuncts.push(b);
                    conjuncts.push(a);
                }
                ir::Expr::Compare { op: CompOp::Eq, .. } | ir::Expr::Matches { .. }
                    if let Some((leaf, texts)) = self.equality(expr) =>
                {
                    if self.equality_anchorable(leaf, &texts) {
                        found.push(Anchorable::Equality { leaf, texts });
                    }
                }
                ir::Expr::Like { .. } | ir::Expr::Or(..) => {
                    if let Some(arms) = self.part_arms(expr) {
                        found.push(Anchorable::Part { arms });
                    }
                }
                ir::Expr::Compare { .. } | ir::Expr::Matches { .. }
                    if let Some((leaf, reads, bound)) = self.bounded(expr) =>
                {
                    if self.archetype_leads(leaf) && !self.reads_every_match(filter, leaf) {
                        continue;
                    }
                    let same = found.iter_mut().find_map(|conjunct| match conjunct {
                        Anchorable::Range {
                            leaf: other,
                            bounds,
                            ..
                        } if *other == leaf => Some(bounds),
                        _ => None,
                    });
                    match same {
                        Some(bounds) => bounds.push(bound),
                        None => found.push(Anchorable::Range {
                            leaf,
                            ranged: reads,
                            bounds: vec![bound],
                        }),
                    }
                }
                ir::Expr::Exists(PathTarget::Data(leaf))
                    if self.range_entry == RangeEntry::Leading
                        && self.ir.domain == QueryDomain::Clinical
                        && leaf_step(self.ir, leaf)
                            .is_some_and(|(types, _)| ehr_type_indexed(types)) =>
                {
                    found.push(Anchorable::Exists { leaf });
                }
                _ => {}
            }
        }
        found
    }

    /// The leaf `expr` compares with a bound or a list a range index serves,
    /// what it reads of a node row and what it keeps.
    fn bounded<'q>(&self, expr: &'q ir::Expr) -> Option<(&'q LeafPath, Ranged, Bound<'q>)> {
        if self.range_entry == RangeEntry::Off {
            return None;
        }
        let (leaf, op, coercion, bound): (&LeafPath, _, _, _) = match expr {
            // NOTE: AQL QUERY master03 §WHERE (`identifiedExpr`): the grammar puts the
            // path on the left of a comparison and the terminal on its right.
            ir::Expr::Compare {
                lhs: Operand::Path(PathTarget::Data(leaf)),
                op,
                rhs: bound @ (Operand::Literal(_) | Operand::Param(_)),
                coercion,
            } => (leaf, *op, *coercion, Bound::Compared(*op, bound)),
            ir::Expr::Matches {
                path: PathTarget::Data(leaf),
                values,
                coercion: Coercion::Magnitude,
            } if !values.is_empty() => {
                let bound = Bound::OneOf(values);
                (leaf, CompOp::Eq, Coercion::Magnitude, bound)
            }
            _ => return None,
        };
        let reads = ranged(leaf, op, coercion)?;
        leaf_step(self.ir, leaf)
            .is_some_and(|(types, _)| reads.binds(types))
            .then_some((leaf, reads, bound))
    }

    /// The leaf `expr` compares and the texts it compares it with, when `expr`
    /// is an equality with a string or a `matches` over a list of strings.
    pub(super) fn equality<'q>(&self, expr: &'q ir::Expr) -> Option<(&'q LeafPath, Vec<&'q str>)>
    where
        'a: 'q,
    {
        match expr {
            // NOTE: a `Raw` (mixed-type) equality with a string compares as text,
            // the numeric branch being taken on a numeric literal alone
            // (`Builder::value_test`), which no string operand is.
            ir::Expr::Compare {
                lhs,
                op: CompOp::Eq,
                rhs,
                coercion: Coercion::Text | Coercion::Raw,
            } => {
                let ((Operand::Path(PathTarget::Data(leaf)), bound)
                | (bound, Operand::Path(PathTarget::Data(leaf)))) = (lhs, rhs)
                else {
                    return None;
                };
                let text = match bound {
                    Operand::Literal(TypedLit::String(text)) => text.as_str(),
                    Operand::Param(name) => self.param_text(name)?,
                    Operand::Literal(_) | Operand::Path(_) | Operand::Function { .. } => {
                        return None;
                    }
                };
                Some((leaf, vec![text]))
            }
            // NOTE: AQL QUERY master03 §matches: a value list holds when the leaf
            // matches one of its items, so it reads as the equalities above.
            ir::Expr::Matches {
                path: PathTarget::Data(leaf),
                values,
                coercion: Coercion::Text | Coercion::Raw,
            } => {
                let texts = values
                    .iter()
                    .map(|bind| self.anchor_text(bind))
                    .collect::<Option<Vec<_>>>()?;
                (!texts.is_empty()).then_some((leaf, texts))
            }
            _ => None,
        }
    }

    /// Whether an equality of `leaf` with one of `texts` has an anchor: the
    /// relationship target's ([`Self::target_anchor`]) or the value's
    /// ([`Self::value_anchor`]).
    fn equality_anchorable(&self, leaf: &LeafPath, texts: &[&str]) -> bool {
        let target = self.ir.domain == QueryDomain::Demographic
            && leaf.anchor.is_empty()
            && leaf.fragment.iter().map(|s| s.name.as_str()).eq([
                "relationships",
                "target",
                "id",
                "value",
            ])
            && texts
                .iter()
                .all(|text| crate::party_binding::derive::container(text).is_some())
            && matches!(
                self.ir.sources.get(leaf.source.0),
                Some(ir::Source::Rm(source)) if matches!(source.scope, ir::VersionScope::Latest)
            );
        let value = text_leaf(&leaf.fragment).is_some()
            && leaf_step(self.ir, leaf).is_some_and(|(types, _)| types.contains("ELEMENT"));
        target || value
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::aql::ir::Params;
    use crate::aql::lineage::ArchetypeLineage;
    use crate::aql::sql::{Builder, SqlCtx};

    /// A population context with no access condition.
    fn population() -> SqlCtx {
        SqlCtx {
            system_id: "anchor.test".to_owned(),
            ehr_ids: Vec::new(),
            ehr_scope_kind: crate::aql::sql::EhrScopeKind::Named,
            ehr_access: crate::access_eval::condition::AccessCondition::default(),
            limit: None,
            offset: None,
            archetype_lineage: Arc::new(ArchetypeLineage::default()),
            policy_parties: crate::aql::sql::readers::PolicyParties::Served,
            access_settings: crate::aql::sql::readers::EhrAccessReaders::Every,
            own_records: None,
            caseload: None,
            care_relationships: crate::aql::sql::readers::CareRelationships::default(),
            composition_reads: crate::aql::sql::composition_reads::CompositionReads::Every,
        }
    }

    /// The conjuncts the shared walk finds in `aql` and the anchors the
    /// flat statement builds from them.
    fn walked_and_built(aql: &str) -> (usize, bool, usize) {
        let ast = openehr_query::parser::parse_str(aql).expect("the AQL parses");
        let params = Params::default();
        let ir = crate::aql::plan(
            &ast,
            &params,
            crate::config::profile::SpecProfile::default(),
        )
        .expect("the AQL plans");
        let ctx = population();
        let mut builder = Builder::new(&ir, &params, &ctx);
        builder.build_from(&ir.contains).expect("the FROM builds");
        let walked = ir
            .filter
            .as_ref()
            .map_or(0, |filter| builder.anchorable(filter).len());
        let takes = builder.takes_anchor();
        let built = builder.value_anchors().expect("the anchors build").len();
        (walked, takes, built)
    }

    /// Whether the flat FROM of `aql` reads its contained nodes inside their
    /// objects.
    fn fences(aql: &str) -> bool {
        let ast = openehr_query::parser::parse_str(aql).expect("the AQL parses");
        let params = Params::default();
        let ir = crate::aql::plan(
            &ast,
            &params,
            crate::config::profile::SpecProfile::default(),
        )
        .expect("the AQL plans");
        let ctx = population();
        let builder = Builder::new(&ir, &params, &ctx);
        builder.takes_anchor()
    }

    /// Every anchor fences the contained nodes, on a leaf only the WHERE
    /// clause reads, on one a SELECT column binds and on the source's own
    /// value; a statement with no anchor leaves them their archetype-index
    /// entry (#6243, #6263).
    #[test]
    fn every_anchor_fences_the_contained_nodes() {
        let leaf = "o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/magnitude";
        let units = "o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/units";
        let time = "o/data[at0001]/events[at0002]/time/value";
        let over = [leaf, " >= 140"].concat();
        let kpa = [units, " = 'kPa'"].concat();
        let count = ["count(", leaf, ")"].concat();
        let projected = ["c/uid/value, ", leaf].concat();
        let sibling = ["c/uid/value, ", units].concat();
        let equal = [leaf, " = 7"].concat();
        // The OBSERVATION's archetype is the entry over a range on an at-code
        // node, so a range fences nothing there unless the statement reads every
        // match (#8473); an equality of a text still does.
        for (select, filter, fenced) in [
            ("c/uid/value", Some(over.as_str()), false),
            (projected.as_str(), Some(over.as_str()), false),
            (sibling.as_str(), Some(over.as_str()), false),
            (sibling.as_str(), Some(kpa.as_str()), true),
            (time, Some(over.as_str()), false),
            (count.as_str(), Some(over.as_str()), true),
            (count.as_str(), Some(equal.as_str()), true),
            ("c/uid/value", Some(equal.as_str()), false),
            ("c/uid/value", None, false),
        ] {
            let aql = observation_query(select, filter);
            assert_eq!(fences(&aql), fenced, "{aql}");
        }
        // Over an OBSERVATION that names no archetype, the range is the entry
        // and fences the contained node.
        let untyped = [UNTYPED_OBSERVATION, " WHERE ", over.as_str()].concat();
        assert!(fences(&untyped), "{untyped}");
        let element = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                       CONTAINS ELEMENT s[at0004] WHERE s/value/magnitude > 7";
        assert!(fences(element), "{element}");
    }

    /// A range whose node names an archetype keeps its entry beside an archetype
    /// source: the index keys the row by that archetype (#7554).
    #[test]
    fn an_archetype_qualified_range_keeps_its_entry() {
        let qualified = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                         CONTAINS ELEMENT s[openEHR-EHR-ELEMENT.body_weight.v1] \
                         WHERE s/value/magnitude > 7";
        assert!(fences(qualified), "{qualified}");
        assert_eq!(walked_and_built(qualified), (1, true, 1), "{qualified}");
        let shared = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
                      CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.timed.v1] \
                      WHERE o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/magnitude > 7";
        assert_eq!(walked_and_built(shared), (0, false, 0), "{shared}");
    }

    /// Beside an archetype the ranges of a statement that reads every match are
    /// one entry with it, and none where another entry may read less or the
    /// statement may stop at its LIMIT (#8473).
    #[test]
    fn a_range_beside_an_archetype_enters_with_it_when_every_match_is_read() {
        let items = "o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/magnitude";
        let over = [items, " > 7"].concat();
        let count = "count(o)";
        let from = "FROM EHR e CONTAINS COMPOSITION c \
                    CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.timed.v1]";
        let time = "o/data[at0001]/events[at0002]/time/value > '2026-01-01'";
        let named = "e/ehr_id/value = '7d44b88c-4199-4bad-97dc-d78268e01398'";
        for (select, filter, order, walked, built) in [
            (count, over.clone(), "", 1, 1),
            (count, [&over, " AND ", time].concat(), "", 2, 1),
            (count, [items, " matches {7, 8}"].concat(), "", 1, 1),
            (
                "o",
                over.clone(),
                [" ORDER BY ", items].concat().as_str(),
                1,
                1,
            ),
            (
                "o",
                over.clone(),
                " ORDER BY c/context/start_time/value",
                0,
                0,
            ),
            ("o", over.clone(), "", 0, 0),
            (
                count,
                [&over, " AND c/context/start_time/value > '2026'"].concat(),
                "",
                0,
                0,
            ),
            (count, [&over, " AND ", named].concat(), "", 0, 0),
            (count, [&over, " OR ", &over].concat(), "", 0, 0),
        ] {
            let aql = format!("SELECT {select} {from} WHERE {filter}{order}");
            assert_eq!(walked_and_built(&aql), (walked, walked > 0, built), "{aql}");
        }
        let every = [
            "SELECT count(o) FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c \
             CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.timed.v1] WHERE ",
            over.as_str(),
        ]
        .concat();
        assert_eq!(walked_and_built(&every), (0, false, 0), "{every}");
    }

    /// A statement over an OBSERVATION that names no archetype, whose ranges
    /// keep their entry.
    const UNTYPED_OBSERVATION: &str =
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o";

    /// `SELECT select FROM` the timed OBSERVATION, `WHERE filter` when given.
    fn observation_query(select: &str, filter: Option<&str>) -> String {
        let from = " FROM EHR e CONTAINS COMPOSITION c \
                    CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.timed.v1]";
        match filter {
            Some(filter) => ["SELECT ", select, from, " WHERE ", filter].concat(),
            None => ["SELECT ", select, from].concat(),
        }
    }

    /// The walk that decides whether the flat FROM reads its contained nodes
    /// inside their objects finds exactly the conjuncts the anchor builder
    /// makes anchors of (#6263).
    #[test]
    fn the_walk_and_the_anchor_builder_agree() {
        let items = "o/data[at0001]/events[at0002]/data[at0003]/items[at0004]";
        let time = "o/data[at0001]/events[at0002]/time/value";
        for (filter, anchors) in [
            (format!("{items}/value/magnitude >= 140"), 1),
            (
                format!("{items}/value/magnitude > 1 AND {items}/value/magnitude < 9"),
                1,
            ),
            (
                format!("{time} >= '2026-01-01' AND {items}/value/magnitude < 9"),
                2,
            ),
            (format!("{items}/value/units = 'kPa'"), 1),
            (
                format!("{items}/value/defining_code/code_string = 'at0008'"),
                1,
            ),
            (format!("{items}/value/value matches {{'a', 'b'}}"), 1),
            (format!("{items}/value/magnitude = 7"), 1),
            (format!("{items}/value/magnitude matches {{7, 8}}"), 1),
            (format!("{items}/value/magnitude != 7"), 0),
            (
                format!("{items}/value/magnitude > 1 OR {items}/value/magnitude > 1"),
                0,
            ),
            (format!("NOT {items}/value/magnitude > 1"), 0),
            ("c/context/start_time/value >= '2026'".to_owned(), 0),
            (
                format!("{items}/value/magnitude > {items}/value/precision"),
                0,
            ),
        ] {
            let aql = [UNTYPED_OBSERVATION, " WHERE ", filter.as_str()].concat();
            let (walked, takes, built) = walked_and_built(&aql);
            assert_eq!((walked, built), (anchors, anchors), "{filter}");
            assert_eq!(takes, anchors > 0, "{filter}");
        }
        for (aql, anchors) in [
            (
                "SELECT p/uid/value FROM PERSON p WHERE p/relationships/target/id/value \
                 = '0190d5a8-2f4e-7c52-9a1e-4f6b2c3d4e5f::ferroehr::1'",
                1,
            ),
            (
                "SELECT p/uid/value FROM PERSON p WHERE p/relationships/target/id/value \
                 = 'not a party'",
                0,
            ),
            (
                "SELECT p/uid/value FROM VERSION v[ALL_VERSIONS] CONTAINS PERSON p \
                 WHERE p/relationships/target/id/value \
                 = '0190d5a8-2f4e-7c52-9a1e-4f6b2c3d4e5f::ferroehr::1'",
                0,
            ),
        ] {
            let (walked, takes, built) = walked_and_built(aql);
            assert_eq!((walked, built), (anchors, anchors), "{aql}");
            assert_eq!(takes, anchors > 0, "{aql}");
        }
    }

    /// In the party store a `LIKE` with three characters in a row has an
    /// anchor, and so has an `OR` that holds one when an index serves every
    /// arm; the clinical store has none.
    #[test]
    fn a_part_of_a_text_has_an_anchor_in_the_party_store() {
        let name = "p/identities/details/items/value/value";
        let nested = "p/identities/details/items/items/value/value";
        let id = "p/details/items/value/id";
        for (filter, anchors) in [
            (format!("{name} LIKE '*roef*'"), 1),
            (format!("{name} LIKE '*Ada*' OR {name} LIKE '*ADA*'"), 1),
            (format!("{name} LIKE '*Ada*' OR {nested} LIKE '*Ada*'"), 1),
            (format!("{name} LIKE '*Ada*' OR {id} = 'SYN-1'"), 1),
            (format!("{name} LIKE '*Ada*' AND {id} = 'SYN-1'"), 2),
            (format!("{name} LIKE '*Ad*'"), 0),
            (format!("{name} LIKE '*195*'"), 0),
            (format!("{name} LIKE '*Ada*' OR {name} LIKE '*A*'"), 0),
            (format!("{name} LIKE '*Ada*' OR p/uid/value = 'x'"), 0),
            (format!("{name} = 'Ada' OR {name} = 'ADA'"), 0),
            (format!("NOT {name} LIKE '*Ada*'"), 0),
        ] {
            let aql = ["SELECT p/uid/value FROM PERSON p WHERE ", filter.as_str()].concat();
            let (walked, takes, built) = walked_and_built(&aql);
            assert_eq!((walked, built), (anchors, anchors), "{aql}");
            assert_eq!(takes, anchors > 0, "{aql}");
        }
        let clinical = [
            UNTYPED_OBSERVATION,
            " WHERE o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/value LIKE '*Ada*'",
        ]
        .concat();
        assert_eq!(walked_and_built(&clinical), (0, false, 0), "{clinical}");
    }
}
