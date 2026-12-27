// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The scalar WHERE tests (QUERY master03 §WHERE, §Operators), the
//! whitelisted scalar functions (§Functions), and the node/source predicate
//! conditions (§Standard predicate, §Node predicate).
//!
//! No openEHR spec governs the SQL shapes — this is our own design. Every
//! operator maps to a typed `sea-query` binary op; string functions extract as
//! text and numeric functions through the magnitude coercion, following each
//! function's declared signature. The WHERE clause's boolean structure and
//! its step bindings live in the `condition` module.

use sea_query::{Expr, ExprTrait, Query};

use crate::aql::error::{AqlError, ExecError, SqlError};
use crate::aql::ir::{
    ArchetypeConstraint, Bind, Coercion, EhrField, LikePattern, NameConstraint, NodeConstraint,
    Operand, PathTarget, RmSource, SUBJECT_IS_SELF, StdPredicate, TypedLit,
};
use crate::db::iden::{Ehr, Node};
use openehr_query::ast::{BuiltinFunction, DateTimeFunction, NumericFunction, StringFunction};
use openehr_query::lexer::CompOp;

use super::archetype::archetype_predicate;
use super::class::{self, Candidates, Members, Partner, Stored, TemporalKinds};
use super::coerce::{coerce_rhs, coerce_value};
use super::compact::{subject_is_self, version_uid_text};
use super::expr::{
    any_of, aql_like_to_sql, binoper, cast, col, derived_col, fragment_source, iden, jsonb_path,
};
use super::from::is_vo_root_type;
use super::jsonpath::jsonpath;
use super::value::path_items;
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
                        .test(|key| self.value_expr(path, ValueMode::Raw(key)));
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
            return partner.compare(op, leaf_left, |key| {
                self.value_expr(target, ValueMode::Raw(key))
            });
        }
        if let (Operand::Path(left), Operand::Path(right)) = (lhs, rhs)
            && let Some(readings) = class::shared_readings(left, right)
        {
            let tests = readings
                .into_iter()
                .map(|shared| {
                    let l = self.value_expr(left, shared.left)?;
                    let test = l.binary(binoper(op), self.value_expr(right, shared.right)?);
                    if !shared.measured {
                        return Ok(test);
                    }
                    let measure = ValueMode::Raw(class::Key::Measure);
                    let l = self.value_expr(left, measure)?;
                    let r = self.value_expr(right, measure)?;
                    Ok(class::where_comparable(l, r, test))
                })
                .collect::<Result<Vec<_>, AqlError>>()?;
            return Ok(class::by_class(tests));
        }
        let l = self.operand_value(lhs, coercion)?;
        let r = self.operand_value(rhs, coercion)?;
        Ok(l.binary(binoper(op), r))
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
                match returned(*func) {
                    Returned::Number => Partner::Number(call),
                    Returned::Flag => Partner::Flag(call),
                    Returned::Text(kinds) => Partner::text(call, kinds, leaf),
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
    /// through [`ehr_id_compare`], the shape the `EHR` class predicate takes
    /// too. Returns `None` (the generic text lowering) for every other shape.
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
    pub(super) fn ehr_id_value(&self, value: &Bind) -> Result<Option<String>, AqlError> {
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

    /// Render a whitelisted scalar function call (QUERY master03 §Functions) to
    /// `PostgreSQL`. Arity was validated at lowering; argument typing follows each
    /// function's declared signature (string args extract as text, numeric args
    /// through the magnitude coercion).
    pub(super) fn scalar_fn_expr(
        &mut self,
        func: BuiltinFunction,
        args: &[Operand],
    ) -> Result<Expr, AqlError> {
        // Arity was validated at lowering, but the argument is still fetched
        // rather than indexed: a lowering defect must surface as a typed reject,
        // never a panic on a request path.
        let arg = |i: usize| -> Result<&Operand, AqlError> {
            args.get(i).ok_or_else(|| {
                AqlError::from(SqlError::Unsupported(format!(
                    "{} called with {} argument(s); argument {i} is missing",
                    func.as_str(),
                    args.len()
                )))
            })
        };
        let text = |this: &mut Self, i: usize| this.operand_value(arg(i)?, Coercion::Text);
        let num = |this: &mut Self, i: usize| this.operand_value(arg(i)?, Coercion::Magnitude);
        Ok(match func {
            BuiltinFunction::String(StringFunction::Length) => {
                Expr::cust_with_exprs("length($1)", [text(self, 0)?])
            }
            // SUBSTRING(expression, position[, length]) — 1-based positions,
            // omitted length extracts to end-of-string (PG substr matches).
            BuiltinFunction::String(StringFunction::Substring) => match args.len() {
                2 => {
                    Expr::cust_with_exprs("substr($1, ($2)::int4)", [text(self, 0)?, num(self, 1)?])
                }
                _ => Expr::cust_with_exprs(
                    "substr($1, ($2)::int4, ($3)::int4)",
                    [text(self, 0)?, num(self, 1)?, num(self, 2)?],
                ),
            },
            // POSITION(substring, expression): 1-based index of the first
            // occurrence, 0 when absent — exactly PG strpos(expression, sub).
            BuiltinFunction::String(StringFunction::Position) => {
                Expr::cust_with_exprs("strpos($2, $1)", [text(self, 0)?, text(self, 1)?])
            }
            // The string function CONTAINS(expression, substring) → Boolean.
            BuiltinFunction::String(StringFunction::Contains) => {
                Expr::cust_with_exprs("(strpos($1, $2) > 0)", [text(self, 0)?, text(self, 1)?])
            }
            BuiltinFunction::String(
                string @ (StringFunction::Concat | StringFunction::ConcatWs),
            ) => {
                let name = if string == StringFunction::Concat {
                    "concat"
                } else {
                    "concat_ws"
                };
                let rendered = (0..args.len())
                    .map(|i| text(self, i))
                    .collect::<Result<Vec<_>, _>>()?;
                let placeholders = (1..=rendered.len())
                    .map(|n| format!("${n}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                Expr::cust_with_exprs(format!("{name}({placeholders})"), rendered)
            }
            BuiltinFunction::Numeric(NumericFunction::Abs) => {
                Expr::cust_with_exprs("abs($1)", [num(self, 0)?])
            }
            BuiltinFunction::Numeric(NumericFunction::Mod) => Expr::cust_with_exprs(
                "mod(($1)::numeric, ($2)::numeric)",
                [num(self, 0)?, num(self, 1)?],
            ),
            // CEIL/FLOOR return Integer (QUERY master03 §Numeric functions).
            BuiltinFunction::Numeric(NumericFunction::Ceil) => {
                Expr::cust_with_exprs("(ceil($1))::int8", [num(self, 0)?])
            }
            BuiltinFunction::Numeric(NumericFunction::Floor) => {
                Expr::cust_with_exprs("(floor($1))::int8", [num(self, 0)?])
            }
            // ROUND(expression[, decimal]) — decimal defaults to 0.
            // NOTE: QUERY master03 §ROUND fixes no mode; the `::numeric` cast
            // pins half-away-from-zero (PostgreSQL docs §Mathematical
            // Functions — numeric ties round away from zero), test-pinned.
            BuiltinFunction::Numeric(NumericFunction::Round) => match args.len() {
                1 => Expr::cust_with_exprs("round(($1)::numeric, 0)", [num(self, 0)?]),
                _ => Expr::cust_with_exprs(
                    "round(($1)::numeric, ($2)::int4)",
                    [num(self, 0)?, num(self, 1)?],
                ),
            },
            // Date/time functions: the exact string formats of QUERY master03
            // §Date and time functions.
            BuiltinFunction::DateTime(DateTimeFunction::CurrentDate) => {
                Expr::cust("to_char(now(), 'YYYY-MM-DD')")
            }
            BuiltinFunction::DateTime(DateTimeFunction::CurrentTime) => {
                Expr::cust("to_char(now(), 'HH24:MI:SS')")
            }
            BuiltinFunction::DateTime(
                DateTimeFunction::CurrentDateTime | DateTimeFunction::Now,
            ) => Expr::cust("to_char(now(), 'YYYY-MM-DD\"T\"HH24:MI:SS.MSTZH:TZM')"),
            BuiltinFunction::DateTime(DateTimeFunction::CurrentTimezone) => {
                Expr::cust("to_char(now(), 'TZH:TZM')")
            }
        })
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
                // A function operand joins the comparison in the requested
                // coercion space like any literal: the date/time functions
                // render ISO-8601 text (QUERY master03 §Date and time
                // functions), which a temporal comparison must cast.
                Ok(match coercion {
                    Coercion::Temporal => cast(expr, "timestamptz"),
                    _ => expr,
                })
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

    /// A standard predicate on the node `node` (QUERY master03 §Standard
    /// predicate), read and compared as the same comparison in WHERE: the
    /// `uid/value` of a versioned object's root is its bound version's
    /// identifier (RM common master06 §Version Identification), which the
    /// stored fragment does not carry, and every other path reads the fragment
    /// under the leaf's [`Coercion`], a mixed-type leaf by the value opposite
    /// it ([`Partner`]).
    ///
    /// # Errors
    /// [`SqlError::UnboundParameter`] for an unbound parameter, and the
    /// [`coerce_rhs`] refusals of a value the leaf's type cannot compare with.
    pub(super) fn std_cond(&self, node: &str, sp: &StdPredicate) -> Result<Expr, AqlError> {
        let root = self.root_version_alias(node);
        let value = self.bind_value(&sp.value)?;
        if let Some(voa) = root.as_deref().filter(|_| is_version_uid(&sp.path)) {
            return Ok(version_uid_text(voa).binary(binoper(sp.op), cast(Expr::val(value), "text")));
        }
        if sp.path == [SUBJECT_IS_SELF] {
            return leaf_test(Stored::whole(subject_is_self(node)), sp, value);
        }
        let jp = jsonpath(&sp.path);
        let refs = self.folder_refs();
        let source = fragment_source(node, Some(&jp), root.as_deref(), refs.as_ref());
        object_leaf_test(source, sp, value)
    }

    /// The comparison of `sp` on the jsonb object `object`, made as the same
    /// comparison in WHERE.
    ///
    /// # Errors
    /// [`SqlError::UnboundParameter`] for an unbound parameter, and the
    /// [`coerce_rhs`] refusals of a value the leaf's type cannot compare with.
    pub(super) fn object_test(&self, object: Expr, sp: &StdPredicate) -> Result<Expr, AqlError> {
        object_leaf_test(object, sp, self.bind_value(&sp.value)?)
    }

    /// The conditions of an RM source's class predicate on its node `alias`
    /// ([`Self::node_constraint_conds`]).
    ///
    /// # Errors
    /// [`SqlError::Unsupported`] for a `uid` predicate on a versioned object
    /// no version is bound beside (an `OR` or `NOT CONTAINS` operand), and
    /// [`SqlError::UnboundParameter`] for an unbound parameter.
    pub(super) fn source_conds(&self, alias: &str, r: &RmSource) -> Result<Vec<Expr>, AqlError> {
        // NOTE: RM common master06 §Version Identification gives a versioned object's root its
        // `uid` from the version, so only a bound version answers the predicate on it.
        let names_uid = |c: &NodeConstraint| c.standard.iter().any(|sp| is_version_uid(&sp.path));
        if r.constraint.any(&names_uid)
            && r.rm_type.names().iter().all(|t| is_vo_root_type(t))
            && self.root_version_alias(alias).is_none()
        {
            return Err(SqlError::Unsupported(
                "a uid predicate on a versioned object reached through OR or NOT CONTAINS"
                    .to_owned(),
            )
            .into());
        }
        self.node_constraint_conds(alias, &r.constraint)
    }

    /// The conditions of a node predicate on the node `node`, all of which
    /// must hold: one for each member, and one for each `OR` group.
    ///
    /// # Errors
    /// [`SqlError::UnboundParameter`] for an unbound parameter, and the
    /// [`Self::std_cond`] refusals.
    pub(super) fn node_constraint_conds(
        &self,
        node: &str,
        c: &NodeConstraint,
    ) -> Result<Vec<Expr>, AqlError> {
        let mut conds = Vec::new();
        if let Some(a) = &c.archetype {
            conds.push(self.archetype_cond(node, a)?);
        }
        if let Some(n) = &c.name {
            conds.push(self.name_cond(node, n)?);
        }
        for sp in &c.standard {
            conds.push(self.std_cond(node, sp)?);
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

/// The comparison of `sp` with `value` on what its path reads of the jsonb
/// `object`; of a path that crosses a list, whether some item meets it, as a
/// comparison in WHERE holds when some element does.
fn object_leaf_test(
    object: Expr,
    sp: &StdPredicate,
    value: sea_query::Value,
) -> Result<Expr, AqlError> {
    // The `value` of a data value of any type is read off the data value, whose
    // `_type` says how it compares.
    let (path, stored): (&[String], fn(Expr) -> Stored) = match sp.path.split_last() {
        Some((_, whole)) if sp.dated => (whole, Stored::below),
        _ => (&sp.path, Stored::whole),
    };
    let jp = jsonpath(path);
    if !sp.multi_valued {
        return leaf_test(stored(jsonb_path(object, &jp, None)), sp, value);
    }
    let part = "part";
    let mut some = Query::select();
    some.expr(Expr::val(1))
        .from_function(path_items(object, &format!("{jp}[*]"), None), iden(part))
        .and_where(leaf_test(stored(derived_col(part, part)), sp, value)?);
    Ok(Expr::exists(some))
}

/// The comparison of `sp` with `value` on the value its path reads.
fn leaf_test(leaf: Stored, sp: &StdPredicate, value: sea_query::Value) -> Result<Expr, AqlError> {
    let types = sp.types.names();
    if sp.coercion == Coercion::Raw {
        let candidates = Candidates {
            types,
            dated: sp.dated,
        };
        return Partner::of(value, candidates)
            .compare(sp.op, true, |key| Ok(class::key(leaf.clone(), key, types)));
    }
    let lhs = coerce_value(leaf, ValueMode::Value(sp.coercion), types);
    Ok(lhs.binary(binoper(sp.op), coerce_rhs(value, sp.coercion)?))
}

/// The class of the value a function answers.
enum Returned {
    Number,
    Flag,
    /// A string, and the kinds of date/time it is.
    Text(Option<TemporalKinds>),
}

/// The class of what `func` answers (QUERY master03 §String functions, §Numeric
/// functions, §Date and time functions, whose results are ISO 8601 strings).
const fn returned(func: BuiltinFunction) -> Returned {
    match func {
        BuiltinFunction::Numeric(_)
        | BuiltinFunction::String(StringFunction::Length | StringFunction::Position) => {
            Returned::Number
        }
        BuiltinFunction::String(StringFunction::Contains) => Returned::Flag,
        BuiltinFunction::String(
            StringFunction::Substring | StringFunction::Concat | StringFunction::ConcatWs,
        )
        | BuiltinFunction::DateTime(DateTimeFunction::CurrentTimezone) => Returned::Text(None),
        BuiltinFunction::DateTime(DateTimeFunction::CurrentTime) => {
            Returned::Text(Some(TemporalKinds::Time))
        }
        BuiltinFunction::DateTime(
            DateTimeFunction::CurrentDate
            | DateTimeFunction::CurrentDateTime
            | DateTimeFunction::Now,
        ) => Returned::Text(Some(TemporalKinds::Date)),
    }
}

/// Whether a standard predicate's path is a versioned object's `uid/value`.
pub(super) fn is_version_uid(path: &[String]) -> bool {
    matches!(path, [uid, value] if uid == "uid" && value == "value")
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
pub(super) fn ehr_id_compare(alias: &str, op: CompOp, raw: &str) -> Expr {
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
