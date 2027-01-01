// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The scalar WHERE tests (QUERY master03 §WHERE, §Operators) and the
//! node/source predicate conditions (§Node predicate; a §Standard predicate is the
//! `standard` module).
//!
//! No openEHR spec governs the SQL shapes — this is our own design. Every
//! operator maps to a typed `sea-query` binary op. The scalar functions are the
//! `function` module, the WHERE clause's boolean structure and its step
//! bindings the `condition` module.

use sea_query::{Expr, ExprTrait, Value};

use crate::aql::compared::Compared;
use crate::aql::error::{AqlError, ExecError, SqlError};
use crate::aql::ir::{
    ArchetypeConstraint, Bind, Coercion, EhrField, LikePattern, NameConstraint, NodeConstraint,
    Operand, PathTarget, RmSource, TypedLit,
};
use crate::aql::ir_impl::function_result;
use crate::db::iden::{Ehr, Node};
use openehr_query::lexer::CompOp;

use super::archetype::archetype_predicate;
use super::class::{Candidates, Side};
use super::coerce::coerce_rhs;
use super::expr::{any_of, aql_like_to_sql, binoper, cast, col};
use super::function::read_as;
use super::head::is_root_only;
use super::listed::Members;
use super::pair::{At, compare_paths};
use super::partner::Partner;
use super::standard::{Start, is_version_uid};
use super::{Builder, ValueMode};

impl Builder<'_> {
    // ── WHERE ──────────────────────────────────────────────────────────────────

    /// Adds the WHERE clause ([`Self::where_condition`]).
    ///
    /// # Errors
    /// [`AqlError`] from the path, parameter and function lowerings.
    pub(super) fn build_where(&mut self) -> Result<(), AqlError> {
        if let Some(cond) = self.where_condition()? {
            self.q.and_where(cond);
        }
        Ok(())
    }

    /// Lowers one comparison, `EXISTS`, `LIKE` or `matches` to its scalar
    /// shape: the path reads one value per row (the bound node, or the first
    /// match below it) and the test applies to that value.
    ///
    /// # Errors
    /// [`AqlError`] from the operand and parameter lowerings.
    pub(super) fn scalar_test(&mut self, expr: &crate::aql::ir::Expr) -> Result<Expr, AqlError> {
        match expr {
            crate::aql::ir::Expr::Compare {
                lhs,
                op,
                rhs,
                coercion,
            } => self.compare_expr(lhs, *op, rhs, *coercion),
            crate::aql::ir::Expr::Exists(target) => Ok(self
                .value_expr(target, ValueMode::Projection)?
                .is_not_null()),
            crate::aql::ir::Expr::Like { path, pattern } => {
                let pat = self.like_pattern(pattern)?;
                let object = self.given_object(path, &pat);
                let like = self
                    .value_expr(path, ValueMode::Value(Coercion::Text))?
                    .like(pat);
                Ok(match object {
                    Some(object) => like.and(object),
                    None => like,
                })
            }
            crate::aql::ir::Expr::Matches {
                path,
                values,
                coercion,
            } => {
                if let Some(given) = self.given_ehrs(path, values)? {
                    return Ok(given);
                }
                if *coercion == Coercion::Raw {
                    return self
                        .raw_members(path, values)?
                        .test(self.truth, |key| self.value_expr(path, ValueMode::Raw(key)));
                }
                let (mode, members) = self.matches_members(values, *coercion)?;
                Ok(self.value_expr(path, mode)?.is_in(members))
            }
            crate::aql::ir::Expr::And(..)
            | crate::aql::ir::Expr::Or(..)
            | crate::aql::ir::Expr::Not(_)
            | crate::aql::ir::Expr::Const(_) => Err(SqlError::Unsupported(
                "a compound expression as a scalar test".to_owned(),
            )
            .into()),
        }
    }

    /// Lowers a comparison: the typed EHR-id fast path, else the generic
    /// operand comparison.
    ///
    /// # Errors
    /// [`AqlError`] from the operand lowerings.
    pub(super) fn compare_expr(
        &mut self,
        lhs: &Operand,
        op: CompOp,
        rhs: &Operand,
        coercion: Coercion,
    ) -> Result<Expr, AqlError> {
        // `e/ehr_id/value = <uuid>` compares as uuid on `ehr.id`, keeping the
        // btree usable where a two-sided text cast would not. uuid equality is
        // case-insensitive, which is also the identifier-equality semantics
        // (BASE base_types master05 §Composite Identifiers and Case).
        if let Some(expr) = self.ehr_id_typed_compare(lhs, op, rhs)? {
            return Ok(expr);
        }
        if let Some((target, partner, leaf_left)) = self.raw_partner(lhs, rhs, coercion)? {
            return partner.compare(op, leaf_left, self.truth, |key| {
                self.value_expr(target, ValueMode::Raw(key))
            });
        }
        if let (Operand::Path(left), Operand::Path(right)) = (lhs, rhs) {
            return compare_paths(Side::of(left), op, Side::of(right), |at, mode| {
                let path = match at {
                    At::Left => left,
                    At::Right => right,
                };
                self.value_expr(path, mode)
            });
        }
        let l = self.operand_value(lhs, coercion)?;
        let r = match self.stated_template(lhs, op, rhs, coercion)? {
            Some(template) => template,
            None => self.operand_value(rhs, coercion)?,
        };
        Ok(l.binary(binoper(op), r))
    }

    /// The template id `rhs` gives, for a comparison of a `COMPOSITION` root's
    /// template id for equality with one the store holds a template under, which the
    /// text then states ([`super::literal::template`]); `None` for any other, and for a
    /// page in an order, whose `LIMIT` the kept plan does not know.
    ///
    /// # Errors
    /// [`SqlError::UnboundParameter`] for an unbound parameter.
    fn stated_template(
        &mut self,
        lhs: &Operand,
        op: CompOp,
        rhs: &Operand,
        coercion: Coercion,
    ) -> Result<Option<Expr>, AqlError> {
        let Operand::Path(PathTarget::Data(leaf)) = lhs else {
            return Ok(None);
        };
        if !self.ir.order_by.is_empty()
            || op != CompOp::Eq
            || coercion != Coercion::Text
            || !super::value::version_template_leaf(self.ir, leaf)
        {
            return Ok(None);
        }
        let given = match rhs {
            Operand::Param(name) => self.param_value(name)?,
            Operand::Literal(literal) => super::expr::literal_value(literal),
            Operand::Path(_) | Operand::Function { .. } => return Ok(None),
        };
        let stated = match given {
            Value::String(Some(id)) => super::literal::template(&id, &self.ctx.archetype_lineage),
            _ => None,
        };
        self.states_template |= stated.is_some();
        Ok(stated)
    }

    /// The path, what it is compared with by class ([`Partner`]) and whether
    /// the path is on the left, for a comparison under `coercion` of one
    /// mixed-type (`Raw`) path with a literal, a parameter or a function; `None`
    /// for any other pair of operands.
    ///
    /// # Errors
    /// [`AqlError`] from the parameter and function lowerings.
    pub(super) fn raw_partner<'o>(
        &mut self,
        lhs: &'o Operand,
        rhs: &'o Operand,
        coercion: Coercion,
    ) -> Result<Option<(&'o PathTarget, Partner, bool)>, AqlError> {
        let (target, other, leaf_left) = match (lhs, rhs) {
            _ if coercion != Coercion::Raw => return Ok(None),
            (Operand::Path(_), Operand::Path(_)) => return Ok(None),
            (Operand::Path(t), other) => (t, other, true),
            (other, Operand::Path(t)) => (t, other, false),
            _ => return Ok(None),
        };
        let leaf = Candidates::of(target);
        let partner = match other {
            Operand::Literal(lit) => Partner::of(super::expr::literal_value(lit), leaf),
            Operand::Param(p) => Partner::of(self.param_value(p)?, leaf),
            Operand::Function { func, args } => {
                let call = self.scalar_fn_expr(*func, args)?;
                match function_result(*func) {
                    Coercion::Magnitude => Partner::number(call, leaf),
                    Coercion::Boolean => Partner::flag(call, leaf),
                    Coercion::Text | Coercion::Temporal | Coercion::Raw => {
                        Partner::computed(call, leaf)
                    }
                }
            }
            Operand::Path(_) => return Ok(None),
        };
        Ok(Some((target, partner, leaf_left)))
    }

    /// The items of a `matches` list on the mixed-type leaf `path`, by class.
    ///
    /// # Errors
    /// [`SqlError::UnboundParameter`] for an unbound parameter.
    pub(super) fn raw_members(
        &self,
        path: &PathTarget,
        values: &[Bind],
    ) -> Result<Members, AqlError> {
        let mut members = Members::default();
        for bind in values {
            members.add(self.bind_value(bind)?, Candidates::of(path));
        }
        Ok(members)
    }

    /// The SQL `LIKE` pattern of an AQL pattern (QUERY master03
    /// §Operators/LIKE).
    ///
    /// # Errors
    /// [`SqlError::UnboundParameter`] for an unbound pattern parameter.
    pub(super) fn like_pattern(&self, pattern: &LikePattern) -> Result<String, AqlError> {
        Ok(match pattern {
            LikePattern::Literal(s) => aql_like_to_sql(s),
            LikePattern::Param(p) => aql_like_to_sql(&self.param_str(p)?),
        })
    }

    /// The extraction mode and the coerced members of a `matches` value list
    /// (QUERY master03 §matches) on a leaf of one known type; a mixed-type leaf
    /// has [`Self::raw_members`].
    ///
    /// # Errors
    /// [`AqlError`] from binding or coercing a member.
    pub(super) fn matches_members(
        &self,
        values: &[Bind],
        coercion: Coercion,
    ) -> Result<(ValueMode, Vec<Expr>), AqlError> {
        let members = values
            .iter()
            .map(|bind| coerce_rhs(self.bind_value(bind)?, coercion))
            .collect::<Result<_, _>>()?;
        Ok((ValueMode::Value(coercion), members))
    }

    /// The EHR-id comparison of `WHERE`: fires for a comparison between an
    /// `EHR.ehr_id/value` path and a string literal or parameter, and lowers it
    /// through [`ehr_id_compare`]. Returns `None` (the generic text lowering) for
    /// every other shape.
    fn ehr_id_typed_compare(
        &mut self,
        lhs: &Operand,
        op: CompOp,
        rhs: &Operand,
    ) -> Result<Option<Expr>, AqlError> {
        let (path, other, flipped) = match (lhs, rhs) {
            (Operand::Path(t), o) if Self::is_ehr_id_target(t) => (t, o, false),
            (o, Operand::Path(t)) if Self::is_ehr_id_target(t) => (t, o, true),
            _ => return Ok(None),
        };
        let bind = match other {
            Operand::Literal(lit) => Bind::Literal(lit.clone()),
            Operand::Param(p) => Bind::Param(p.clone()),
            _ => return Ok(None),
        };
        let Some(raw) = self.ehr_id_value(&bind)? else {
            return Ok(None);
        };
        let PathTarget::Ehr { source, .. } = path else {
            return Ok(None);
        };
        let alias = self
            .ehr_alias
            .get(&source.0)
            .cloned()
            .ok_or_else(|| SqlError::Unsupported("EHR path without a bound EHR".to_owned()))?;
        let op = if flipped { flip(op) } else { op };
        Ok(Some(ehr_id_compare(&alias, op, &raw)))
    }

    /// The string an EHR id is compared against: a string literal, or a
    /// parameter's value as text; `None` for any other literal.
    ///
    /// # Errors
    /// [`SqlError::UnboundParameter`] for an unbound or `NULL` parameter.
    fn ehr_id_value(&self, value: &Bind) -> Result<Option<String>, AqlError> {
        Ok(match value {
            Bind::Literal(TypedLit::String(s) | TypedLit::Temporal(s)) => Some(s.clone()),
            Bind::Param(p) => Some(self.param_str(p)?),
            Bind::Literal(_) => None,
        })
    }

    /// Whether a path target addresses the EHR id (`e/ehr_id/value` or the
    /// bare `e/ehr_id`).
    fn is_ehr_id_target(t: &PathTarget) -> bool {
        matches!(
            t,
            PathTarget::Ehr {
                field: EhrField::EhrId | EhrField::Whole,
                ..
            }
        )
    }

    pub(super) fn operand_value(
        &mut self,
        op: &Operand,
        coercion: Coercion,
    ) -> Result<Expr, AqlError> {
        match op {
            Operand::Path(t) => self.value_expr(t, ValueMode::Value(coercion)),
            Operand::Literal(lit) => coerce_rhs(super::expr::literal_value(lit), coercion),
            Operand::Param(p) => coerce_rhs(self.param_value(p)?, coercion),
            Operand::Function { func, args } => {
                let expr = self.scalar_fn_expr(*func, args)?;
                read_as(expr, function_result(*func), coercion, func.as_str())
            }
        }
    }

    // ── source / node predicates ───────────────────────────────────────────────

    /// The predicate that selects the data of the archetype `a` and of its
    /// specialisations on the node `node`.
    ///
    /// # Errors
    /// [`ExecError::UnreadableParent`] when a stored artefact may specialise
    /// `a` and nobody knows whether it does, and [`SqlError::UnboundParameter`]
    /// for an unbound parameter.
    pub(super) fn archetype_cond(
        &self,
        node: &str,
        a: &ArchetypeConstraint,
    ) -> Result<Expr, AqlError> {
        let value = match a {
            ArchetypeConstraint::NodeCode(c) | ArchetypeConstraint::Archetype(c) => c.clone(),
            ArchetypeConstraint::Param(p) => self.param_str(p)?,
        };
        let lineage = &self.ctx.archetype_lineage;
        if let Some(unplaced) = lineage.in_the_way(&value) {
            return Err(ExecError::UnreadableParent {
                archetype: value,
                artefact: unplaced.artefact.clone(),
            }
            .into());
        }
        Ok(archetype_predicate(node, &value, lineage))
    }

    pub(super) fn name_cond(&self, node: &str, n: &NameConstraint) -> Result<Expr, AqlError> {
        match n {
            NameConstraint::Value(s) => Ok(col(node, Node::Name).eq(Expr::val(s.clone()))),
            NameConstraint::Param(p) => Ok(col(node, Node::Name).eq(Expr::val(self.param_str(p)?))),
            // The canonical expansion of the coded-name shortcut (QUERY
            // master03-syntax §Node predicate): code_string AND
            // terminology_id/value compared separately; the informational
            // `|value|` tail was already dropped at analysis. Both sides are
            // promoted columns of `node`, written by the decomposer at commit,
            // so a coded-name predicate is two column comparisons rather than
            // two JSON probes.
            NameConstraint::TermCode { terminology, code } => Ok(col(node, Node::NameCode)
                .eq(Expr::val(code.clone()))
                .and(col(node, Node::NameTerminology).eq(Expr::val(terminology.clone())))),
        }
    }

    /// The conditions of an RM source's class predicate on its node `alias`
    /// ([`Self::node_constraint_conds`]).
    ///
    /// # Errors
    /// [`SqlError::Unsupported`] for a `uid` predicate on a `FOLDER` of a
    /// subquery, and [`SqlError::UnboundParameter`] for an unbound parameter.
    pub(super) fn source_conds(&self, alias: &str, r: &RmSource) -> Result<Vec<Expr>, AqlError> {
        // NOTE: RM common master06 §Version Identification gives the root of a versioned object
        // its `uid` from the version, and a FOLDER may nest, so it need not be that root.
        let names_uid = |c: &NodeConstraint| {
            c.standard.iter().any(|sp| {
                is_version_uid(&sp.path.names)
                    || matches!(&sp.value, Compared::Path(other) if is_version_uid(&other.names))
            })
        };
        if self.branch_versions.contains_key(alias)
            && !is_root_only(&r.rm_type)
            && r.constraint.any(&names_uid)
        {
            return Err(SqlError::Unsupported(
                "a uid predicate on a FOLDER reached through OR or NOT CONTAINS".to_owned(),
            )
            .into());
        }
        self.node_constraint_conds(alias, &r.constraint)
    }

    /// The conditions of a node predicate on the node `node`, all of which
    /// must hold: one for each member, and one for each `OR` group, those that
    /// read one element or node together as one ([`Self::one_value_conds`]).
    ///
    /// # Errors
    /// [`SqlError::UnboundParameter`] for an unbound parameter, and the
    /// [`Self::standard_test`] refusals.
    pub(super) fn node_constraint_conds(
        &self,
        node: &str,
        c: &NodeConstraint,
    ) -> Result<Vec<Expr>, AqlError> {
        if let Some(conds) = self.one_value_conds(Start::Node(node), c)? {
            return Ok(conds);
        }
        let mut conds = Vec::new();
        if let Some(a) = &c.archetype {
            conds.push(self.archetype_cond(node, a)?);
        }
        if let Some(n) = &c.name {
            conds.push(self.name_cond(node, n)?);
        }
        for sp in &c.standard {
            conds.push(self.standard_test(Start::Node(node), sp)?);
        }
        for members in &c.any_of {
            let members: Vec<Vec<Expr>> = members
                .iter()
                .map(|member| self.node_constraint_conds(node, member))
                .collect::<Result<_, _>>()?;
            conds.push(any_of(members));
        }
        Ok(conds)
    }
}

/// Lowers `ehr.id <op> raw`, the one EHR-id comparison of the `EHR` class
/// predicate and of `WHERE`.
///
/// `EHR.ehr_id` is a `HIER_OBJECT_ID` whose `value` is a `String` (RM 1.2.0
/// `EHR`, BASE `OBJECT_ID`), so a value that is not a UUID is a legal operand
/// that equals no stored id: `=` is constant false and `!=` constant true,
/// never a cast error. A UUID compares as `uuid` on `ehr.id`, which keeps the
/// index usable and is case-insensitive, the identifier-equality semantics
/// (BASE `base_types` master05 §Composite Identifiers and Case). An ordering
/// operator compares the id's text, the string comparison QUERY master03
/// §Comparison operators defines.
fn ehr_id_compare(alias: &str, op: CompOp, raw: &str) -> Expr {
    match op {
        CompOp::Eq | CompOp::Ne => match raw.parse::<uuid::Uuid>() {
            Ok(u) => {
                col(alias, Ehr::Id).binary(binoper(op), cast(Expr::val(u.to_string()), "uuid"))
            }
            Err(_) => Expr::val(matches!(op, CompOp::Ne)),
        },
        _ => cast(col(alias, Ehr::Id), "text")
            .binary(binoper(op), cast(Expr::val(raw.to_owned()), "text")),
    }
}

/// The operator with its operands swapped (`a < b` is `b > a`).
fn flip(op: CompOp) -> CompOp {
    match op {
        CompOp::Lt => CompOp::Gt,
        CompOp::Gt => CompOp::Lt,
        CompOp::Le => CompOp::Ge,
        CompOp::Ge => CompOp::Le,
        CompOp::Eq | CompOp::Ne => op,
    }
}
