// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! AST → typed IR lowering (our own engine). Covers the full accepted feature
//! envelope; every rejected
//! construct maps to a precise [`AqlFeatureError`].

use openehr_query::ast::{
    AggregateCall, BuiltinFunction, ClassExprOperand, ColumnExpr, CompareOperand, ContainsExpr,
    DateTimeFunction, FunctionCall, IdentifiedExpr, LikeOperand, MatchesOperand, NumericFunction,
    OrderByExpr, SelectQuery, SortOrder, StatFunc, StringFunction, Terminal, TopDirection,
    ValueListItem, VersionPredicate, WhereExpr,
};
use openehr_rm::v1_2::model;

use super::analyze::{
    Binding, BindingKind, Bindings, analyze_path, param_name, resolve_ehr_predicate,
    resolve_node_predicate, typed_lit,
};
use super::brackets;
use super::error::{AnalysisError, AqlError, AqlFeatureError, SqlError};
use super::ir::{
    AggFunc, Bind, Coercion, Contained, ContainsTree, EhrConstraint, EhrSource, Expr, LikePattern,
    Link, Operand, OrderKey, PathTarget, QueryDomain, QueryIr, RmSource, SelectColumn, SelectValue,
    Source, SourceId, TypeSet, VersionScope, VersionSource,
};
use super::operand::{as_text, comparison_coercion, read_as_text, retype_temporal};
use super::sql::class::comparison;
use super::version_path::{last_attestation, resolve_version_predicate};
use crate::versioning::Kind;

/// The demographic versioned-object kinds the RM class `rm_type` covers: its
/// concrete descendants, itself included when it is concrete, or `None` when
/// any of them is no demographic versioned object or the class is unknown.
///
/// The experimental demographic extension serves every such class as a root:
/// the five concrete `PARTY` classes, the abstract `PARTY` and `ACTOR` over
/// the concrete classes the RM model lists below them (RM demographic
/// `master02-demographic_package.adoc` §Class Descriptions), and a standalone
/// `PARTY_RELATIONSHIP` container. QUERY `AQL/master03-syntax.adoc` §Query
/// structure, FROM admits any class the RM defines ("All the classes
/// referenced by the `FROM` clause should be defined by the RM") and names
/// clinical classes only as examples; the demographic semantics are our own
/// design.
fn demographic_kinds(rm_type: &str) -> Option<Vec<Kind>> {
    let class = model::class(rm_type)?;
    class
        .descendants
        .iter()
        .map(|t| Kind::from_type(t).filter(|k| k.is_demographic()))
        .collect::<Option<Vec<_>>>()
        .filter(|kinds| !kinds.is_empty())
}

/// Whether every concrete class `rm_type` covers is a `PARTY`: the roots an
/// `EHR_STATUS.subject` reference can name, so the roots the join to an
/// `EHR` serves (RM ehr master04 §EHR Status; `PARTY_SELF.external_ref` is a
/// `PARTY_REF`).
pub(crate) fn is_party_class(rm_type: &str) -> bool {
    demographic_kinds(rm_type).is_some_and(|kinds| kinds.iter().all(|k| k.is_party()))
}

/// Lowers one parsed [`SelectQuery`] into a [`QueryIr`] (without parameter-
/// presence validation, which [`super::plan`] performs).
pub(crate) fn lower(
    query: &SelectQuery,
    profile: crate::config::profile::SpecProfile,
) -> Result<QueryIr, AqlError> {
    let mut planner = Planner::for_profile(profile);
    let contains = planner.lower_from(&query.from, None)?;
    let domain = planner.domain(&contains)?;

    let select = query
        .select
        .columns
        .iter()
        .map(|c| planner.lower_select_column(c))
        .collect::<Result<Vec<_>, _>>()?;
    refuse_mixed_aggregates(&select)?;

    let filter = query
        .where_
        .as_ref()
        .map(|w| planner.lower_where(w))
        .transpose()?;

    let order_by = query
        .order_by
        .iter()
        .map(|o| planner.lower_order_by(o))
        .collect::<Result<Vec<_>, _>>()?;

    let (limit, offset, limit_is_top) = lower_limit(query)?;

    let ir = QueryIr {
        domain,
        sources: planner.sources,
        contains,
        filter,
        select,
        order_by,
        distinct: query.select.distinct,
        limit,
        limit_is_top,
        offset,
        params: Vec::new(), // filled by `plan`
    };
    brackets::all_applied(query, &ir)?;
    Ok(ir)
}

/// Refuse a SELECT that mixes an aggregate with a plain projection.
fn refuse_mixed_aggregates(select: &[SelectColumn]) -> Result<(), AqlError> {
    let has_aggregate = select
        .iter()
        .any(|c| matches!(c.value, SelectValue::Aggregate { .. }));
    let has_plain = select
        .iter()
        .any(|c| matches!(c.value, SelectValue::Path(_) | SelectValue::Function { .. }));
    if has_aggregate && has_plain {
        return Err(AqlFeatureError::MixedAggregateProjection.into());
    }
    Ok(())
}

/// What a class expression stands under in the FROM clause.
#[derive(Debug, Clone)]
struct Above<'q> {
    /// The class there.
    class: &'q str,
    /// Its `CONTAINS` or `NOT CONTAINS`.
    link: Link,
    /// Whether the expression is all it names, with no `AND` or `OR` beside.
    alone: bool,
    /// The versions a VERSION at or above it selects.
    scope: VersionScope,
}

impl Above<'_> {
    /// The versions a `class` is read at here.
    fn scope_of(&self, class: &str) -> VersionScope {
        match &self.scope {
            // NOTE: QUERY master03 §Version predicate, it selects "the versions of a versioned
            // object": what a FOLDER refers to is another one, and without a VERSION of its own it
            // is read at its latest. A FOLDER may be content of the same version.
            VersionScope::Predicate(_) if self.class == "FOLDER" && class != "FOLDER" => {
                VersionScope::Latest
            }
            scope => scope.clone(),
        }
    }

    /// Refuses the `class`, a `VERSION` or a `VERSIONED_OBJECT`, that nothing here
    /// holds; `names` says whether it states a class it contains.
    ///
    /// An EHR holds versioned objects, a `FOLDER` refers to them, and a
    /// `VERSIONED_OBJECT` has versions (RM ehr master04 §The Parts of the EHR, RM
    /// common master05 and master06 §Versioned Objects). What a version holds is
    /// content, but for the original version in the `item` of an
    /// `IMPORTED_VERSION` (RM common master06), which no path or class reaches here.
    ///
    /// # Errors
    /// [`AqlFeatureError::UnsupportedContainment`] naming both classes, and
    /// [`SqlError::Unsupported`] for a VERSION below a VERSION, and for a
    /// `VERSIONED_OBJECT` over anything but the one VERSION it contains.
    fn holds_version(&self, class: &str, names: bool) -> Result<(), AqlError> {
        match self.class {
            "EHR" => Ok(()),
            "FOLDER" if names => Ok(()),
            "VERSIONED_OBJECT" if class == "VERSION" => {
                if self.alone && self.link == Link::Contains {
                    return Ok(());
                }
                Err(SqlError::Unsupported(
                    "a VERSIONED_OBJECT over a VERSION under NOT CONTAINS, AND or OR; \
                     name the VERSION under the EHR"
                        .to_owned(),
                )
                .into())
            }
            "VERSION" if class == "VERSION" => {
                Err(SqlError::Unsupported("VERSION CONTAINS VERSION".to_owned()).into())
            }
            above => Err(AqlFeatureError::UnsupportedContainment(
                above.to_owned(),
                class.to_owned(),
            )
            .into()),
        }
    }
}

/// The FROM-clause lowering state: the growing source list and variable
/// bindings.
#[derive(Debug, Default)]
struct Planner {
    sources: Vec<Source>,
    bindings: Bindings,
    /// Every operand whose concrete types are all demographic versioned objects,
    /// with the class it names.
    party_roots: Vec<(SourceId, String)>,
    /// The class of every operand whose concrete types are all clinical
    /// versioned-object roots (`COMPOSITION`, `FOLDER`, …), and `EHR`.
    clinical_classes: Vec<String>,
}

impl Planner {
    fn for_profile(profile: crate::config::profile::SpecProfile) -> Self {
        let mut p = Self::default();
        p.bindings.profile = profile;
        p
    }
}

impl Planner {
    fn next_id(&self) -> SourceId {
        SourceId(self.sources.len())
    }

    /// Decides the domain the lowered FROM tree reads.
    ///
    /// A query with no demographic root is clinical. A demographic root makes
    /// the query demographic when it is the outermost class (optionally under
    /// `VERSION`), the only demographic root, and the query names no `EHR` or
    /// clinical versioned object. No openEHR spec governs AQL over a
    /// demographic repository: our own design.
    ///
    /// # Errors
    /// [`AqlFeatureError::DemographicWithClinical`] when the query also names
    /// a clinical class, and [`AqlFeatureError::DemographicRootPlacement`]
    /// for any other placement of a demographic root.
    fn domain(&self, contains: &ContainsTree) -> Result<QueryDomain, AqlError> {
        let Some((root, class)) = self.party_roots.first() else {
            return Ok(QueryDomain::Clinical);
        };
        if let Some(other) = self.clinical_classes.first() {
            return Err(AqlFeatureError::DemographicWithClinical {
                party: class.clone(),
                other: other.clone(),
            }
            .into());
        }
        if let Some((_, second)) = self.party_roots.get(1) {
            return Err(AqlFeatureError::DemographicRootPlacement(second.clone()).into());
        }
        if self.outermost(contains) != Some(*root) {
            return Err(AqlFeatureError::DemographicRootPlacement(class.clone()).into());
        }
        Ok(QueryDomain::Demographic)
    }

    /// The outermost class operand of `tree`, looking through `VERSION`
    /// envelopes; `None` for a top-level `AND`/`OR`.
    fn outermost(&self, tree: &ContainsTree) -> Option<SourceId> {
        let ContainsTree::Operand { source, contained } = tree else {
            return None;
        };
        match self.sources.get(source.0) {
            Some(Source::Version(_)) => match contained.as_deref() {
                Some(Contained {
                    link: Link::Contains,
                    tree,
                }) => self.outermost(tree),
                _ => None,
            },
            _ => Some(*source),
        }
    }

    // ── FROM ────────────────────────────────────────────────────────────────

    fn lower_from(
        &mut self,
        expr: &ContainsExpr,
        above: Option<&Above<'_>>,
    ) -> Result<ContainsTree, AqlError> {
        match expr {
            ContainsExpr::And(a, b) | ContainsExpr::Or(a, b) => {
                let beside = above.map(|above| Above {
                    alone: false,
                    ..above.clone()
                });
                let a = Box::new(self.lower_from(a, beside.as_ref())?);
                let b = Box::new(self.lower_from(b, beside.as_ref())?);
                Ok(match expr {
                    ContainsExpr::And(..) => ContainsTree::And(a, b),
                    _ => ContainsTree::Or(a, b),
                })
            }
            ContainsExpr::Contained { operand, contains } => {
                let class = match operand {
                    ClassExprOperand::Class { rm_type, .. } => rm_type.as_str(),
                    ClassExprOperand::Version { .. } => "VERSION",
                };
                if let Some(above) = above
                    && matches!(class, "VERSION" | "VERSIONED_OBJECT")
                {
                    above.holds_version(class, contains.as_ref().is_some_and(|cc| !cc.negated))?;
                }
                let (source, scope) = self.lower_operand(operand, above)?;
                let contained = contains
                    .as_ref()
                    .map(|cc| -> Result<_, AqlError> {
                        let link = if cc.negated {
                            Link::NotContains
                        } else {
                            Link::Contains
                        };
                        let above = Above {
                            class,
                            link,
                            alone: true,
                            scope: scope.clone(),
                        };
                        let tree = self.lower_from(&cc.expr, Some(&above))?;
                        Ok(Box::new(Contained { link, tree }))
                    })
                    .transpose()?;
                Ok(ContainsTree::Operand { source, contained })
            }
        }
    }

    /// Lower one class/version operand, returning its [`SourceId`] and the
    /// version scope to propagate to its contained children.
    fn lower_operand(
        &mut self,
        operand: &ClassExprOperand,
        above: Option<&Above<'_>>,
    ) -> Result<(SourceId, VersionScope), AqlError> {
        match operand {
            ClassExprOperand::Class {
                rm_type,
                variable,
                predicate,
            } => {
                let id = self.next_id();
                let scope = above.map_or(VersionScope::Latest, |above| above.scope_of(rm_type));
                if rm_type == "VERSIONED_OBJECT" {
                    if predicate.is_some() {
                        return Err(
                            AqlFeatureError::UnsupportedPathPredicate(rm_type.clone()).into()
                        );
                    }
                    // Opens no relation: like a VERSION envelope it adopts the
                    // version group of what it contains, and imposes no scope
                    // of its own (RM common master06 §VERSIONED_OBJECT).
                    self.sources.push(Source::Version(VersionSource {
                        id,
                        var: variable.clone(),
                        scope: scope.clone(),
                    }));
                    if let Some(v) = variable {
                        self.bind(v, id, BindingKind::VersionedObject)?;
                    }
                } else if rm_type == "EHR" {
                    self.clinical_classes.push(rm_type.clone());
                    self.lower_ehr_operand(id, variable.as_deref(), predicate.as_ref())?;
                } else {
                    self.lower_rm_operand(
                        id,
                        rm_type,
                        variable.as_deref(),
                        predicate.as_ref(),
                        scope.clone(),
                    )?;
                }
                Ok((id, scope))
            }
            ClassExprOperand::Version {
                variable,
                predicate,
            } => {
                let id = self.next_id();
                let scope = match predicate {
                    None | Some(VersionPredicate::Latest) => VersionScope::Latest,
                    Some(VersionPredicate::All) => VersionScope::All,
                    Some(VersionPredicate::Standard(sp)) => {
                        VersionScope::Predicate(resolve_version_predicate(sp)?)
                    }
                };
                self.sources.push(Source::Version(VersionSource {
                    id,
                    var: variable.clone(),
                    scope: scope.clone(),
                }));
                if let Some(v) = variable {
                    self.bind(v, id, BindingKind::Version)?;
                }
                Ok((id, scope))
            }
        }
    }

    /// Registers an `EHR` operand as an EHR source and binds its variable.
    ///
    /// # Errors
    /// The EHR-predicate lowering rejections, and a duplicate variable
    /// binding.
    fn lower_ehr_operand(
        &mut self,
        id: SourceId,
        variable: Option<&str>,
        predicate: Option<&openehr_query::ast::PathPredicate>,
    ) -> Result<(), AqlError> {
        let mut constraint = EhrConstraint::default();
        if let Some(predicate) = predicate {
            Self::lower_ehr_predicate(predicate, &mut constraint)?;
        }
        self.sources.push(Source::Ehr(EhrSource {
            id,
            var: variable.map(str::to_owned),
            constraint,
        }));
        if let Some(v) = variable {
            self.bind(v, id, BindingKind::Ehr)?;
        }
        Ok(())
    }

    /// Registers an RM structure/VO-class operand as an RM source and binds
    /// its variable.
    ///
    /// # Errors
    /// [`AnalysisError::UnknownClass`] for a class the RM model does not
    /// declare, [`AnalysisError::ClassNotInProfile`] for one outside the
    /// active `spec_profile`'s generation set,
    /// [`AqlFeatureError::UnsupportedSourceClass`] for a class no concrete
    /// descendant of which is a structure type, plus the node-predicate
    /// rejections and a duplicate variable binding.
    fn lower_rm_operand(
        &mut self,
        id: SourceId,
        rm_type: &str,
        variable: Option<&str>,
        predicate: Option<&openehr_query::ast::PathPredicate>,
        scope: VersionScope,
    ) -> Result<(), AqlError> {
        let class =
            model::class(rm_type).ok_or_else(|| AnalysisError::UnknownClass(rm_type.to_owned()))?;
        if !crate::aql::analyze::profile_defines_class(self.bindings.profile, rm_type) {
            return Err(AnalysisError::ClassNotInProfile {
                class: rm_type.to_owned(),
                profile: self.bindings.profile.as_str(),
                generation: self.bindings.profile.rm().spec_version(),
            }
            .into());
        }
        let concrete = TypeSet::new(class.descendants.iter().map(|s| (*s).to_owned()).collect());
        let kinds: Vec<Option<Kind>> = concrete
            .names()
            .iter()
            .map(|t| Kind::from_type(t))
            .collect();
        if kinds.iter().all(|k| k.is_some_and(Kind::is_demographic)) {
            self.party_roots.push((id, rm_type.to_owned()));
        } else if !concrete
            .names()
            .iter()
            .any(|t| crate::storage::structure::is_structure_type(t))
        {
            return Err(AqlFeatureError::UnsupportedSourceClass(rm_type.to_owned()).into());
        } else if kinds.iter().all(|k| k.is_some_and(|k| !k.is_demographic())) {
            self.clinical_classes.push(rm_type.to_owned());
        }
        let constraint = predicate
            .map(|p| resolve_node_predicate(p, &concrete, self.bindings.profile))
            .transpose()?
            .unwrap_or_default();
        self.sources.push(Source::Rm(RmSource {
            id,
            var: variable.map(str::to_owned),
            rm_type: concrete.clone(),
            constraint,
            scope,
        }));
        if let Some(v) = variable {
            self.bind(v, id, BindingKind::Rm(concrete))?;
        }
        Ok(())
    }

    /// Adds what an EHR class predicate asks to `out`: a standard predicate on
    /// an EHR field (`ehr_id/value=$id`), or an `AND`/`OR` tree of them.
    fn lower_ehr_predicate(
        pred: &openehr_query::ast::PathPredicate,
        out: &mut EhrConstraint,
    ) -> Result<(), AqlError> {
        use openehr_query::ast::PathPredicate;
        match pred {
            PathPredicate::Standard(sp) => {
                out.predicates.push(resolve_ehr_predicate(sp)?);
                Ok(())
            }
            PathPredicate::Node(np) => Self::lower_ehr_node(np, out),
            PathPredicate::Archetype(_) => Err(AnalysisError::TypeMismatch(
                "EHR does not take an archetype predicate".to_owned(),
            )
            .into()),
        }
    }

    /// Adds what the node predicate `np` asks of an EHR to `out`.
    fn lower_ehr_node(
        np: &openehr_query::ast::NodePredicate,
        out: &mut EhrConstraint,
    ) -> Result<(), AqlError> {
        use openehr_query::ast::NodePredicate;
        match np {
            NodePredicate::Standard(sp) => {
                out.predicates.push(resolve_ehr_predicate(sp)?);
                Ok(())
            }
            NodePredicate::And(a, b) => {
                Self::lower_ehr_node(a, out)?;
                Self::lower_ehr_node(b, out)
            }
            NodePredicate::Or(a, b) => {
                let mut members = Vec::new();
                for side in [a, b] {
                    let mut member = EhrConstraint::default();
                    Self::lower_ehr_node(side, &mut member)?;
                    members.push(member);
                }
                out.any_of.push(members);
                Ok(())
            }
            _ => {
                Err(AnalysisError::TypeMismatch("unsupported EHR predicate form".to_owned()).into())
            }
        }
    }

    /// Bind a FROM variable, rejecting a name already declared by another
    /// class expression (variable names must be unique within an AQL
    /// statement — QUERY master03 §Variables/Syntax; names are
    /// case-insensitive, so the uniqueness check folds case).
    fn bind(&mut self, name: &str, source: SourceId, kind: BindingKind) -> Result<(), AqlError> {
        if self.bindings.contains(name) {
            return Err(AnalysisError::DuplicateVariable(name.to_owned()).into());
        }
        self.bindings.insert(name, Binding { source, kind });
        Ok(())
    }

    // ── SELECT ────────────────────────────────────────────────────────────────

    fn lower_select_column(
        &self,
        col: &openehr_query::ast::SelectExpr,
    ) -> Result<SelectColumn, AqlError> {
        let value = match &col.column {
            ColumnExpr::Path(p) => SelectValue::Path(analyze_path(p, &self.bindings)?),
            ColumnExpr::Primitive(p) => SelectValue::Literal(typed_lit(p)),
            ColumnExpr::Aggregate(agg) => self.lower_aggregate(agg)?,
            ColumnExpr::Function(f) => {
                if let Some(target) = last_attestation(f, &self.bindings)? {
                    SelectValue::Path(target)
                } else {
                    let (func, args) = self.lower_function(f)?;
                    SelectValue::Function { func, args }
                }
            }
        };
        // The RESULT_SET column `path` echoes the query's own path text
        // (ITS-REST 1.1.0 RESULT_SET; the CNF query goldens compare it verbatim).
        let path = match &col.column {
            ColumnExpr::Path(p) => Some(p.column_path_text()),
            _ => None,
        };
        Ok(SelectColumn {
            value,
            alias: col.alias.clone(),
            path,
        })
    }

    fn lower_aggregate(&self, agg: &AggregateCall) -> Result<SelectValue, AqlError> {
        match agg {
            AggregateCall::Count { distinct, path } => Ok(SelectValue::Aggregate {
                func: AggFunc::Count,
                arg: path
                    .as_ref()
                    .map(|p| analyze_path(p, &self.bindings))
                    .transpose()?,
                distinct: *distinct,
            }),
            AggregateCall::Stat { func, path } => {
                let target = analyze_path(path, &self.bindings)?;
                // SUM/AVG accept Integer/Real input only (QUERY master03
                // §Functions/SUM, AVG) — a textual/temporal/boolean leaf is a
                // typed reject, never a silent NULL coercion.
                if matches!(func, StatFunc::Sum | StatFunc::Avg)
                    && let Some(got) = non_numeric_leaf(&target)
                {
                    return Err(AnalysisError::AggregateInputType {
                        func: if matches!(func, StatFunc::Sum) {
                            "SUM"
                        } else {
                            "AVG"
                        },
                        got,
                    }
                    .into());
                }
                Ok(SelectValue::Aggregate {
                    func: match func {
                        StatFunc::Min => AggFunc::Min,
                        StatFunc::Max => AggFunc::Max,
                        StatFunc::Sum => AggFunc::Sum,
                        StatFunc::Avg => AggFunc::Avg,
                    },
                    arg: Some(as_text(target, false)),
                    distinct: false,
                })
            }
        }
    }

    // ── WHERE ───────────────────────────────────────────────────────────────

    fn lower_where(&self, expr: &WhereExpr) -> Result<Expr, AqlError> {
        match expr {
            WhereExpr::Identified(ie, _) => self.lower_identified(ie),
            WhereExpr::Not(w) => Ok(Expr::Not(Box::new(self.lower_where(w)?))),
            WhereExpr::And(a, b) => Ok(Expr::And(
                Box::new(self.lower_where(a)?),
                Box::new(self.lower_where(b)?),
            )),
            WhereExpr::Or(a, b) => Ok(Expr::Or(
                Box::new(self.lower_where(a)?),
                Box::new(self.lower_where(b)?),
            )),
        }
    }

    fn lower_identified(&self, ie: &IdentifiedExpr) -> Result<Expr, AqlError> {
        match ie {
            IdentifiedExpr::Resolved(b) => Ok(Expr::Const(*b)),
            IdentifiedExpr::Exists(path) => Ok(Expr::Exists(analyze_path(path, &self.bindings)?)),
            IdentifiedExpr::Compare { lhs, op, rhs } => {
                let mut lhs = self.lower_compare_operand(lhs)?;
                let mut rhs = self.lower_terminal(rhs)?;
                let coercion = comparison_coercion(&lhs, &rhs);
                if coercion == Coercion::Temporal {
                    retype_temporal(&mut lhs);
                    retype_temporal(&mut rhs);
                }
                Ok(Expr::Compare {
                    lhs,
                    op: *op,
                    rhs,
                    coercion,
                })
            }
            IdentifiedExpr::Like { path, operand } => Ok(Expr::Like {
                path: as_text(analyze_path(path, &self.bindings)?, true),
                pattern: match operand {
                    LikeOperand::String(s) => LikePattern::Literal(s.clone()),
                    LikeOperand::Parameter(p) => LikePattern::Param(param_name(p)),
                },
            }),
            IdentifiedExpr::Matches { path, operand } => {
                let target = analyze_path(path, &self.bindings)?;
                let coercion = comparison(&target);
                let values = match operand {
                    MatchesOperand::ValueList(items) => items
                        .iter()
                        .map(bind_from_value_item)
                        .collect::<Result<Vec<_>, _>>()?,
                    MatchesOperand::Terminology(_) => {
                        return Err(AqlFeatureError::MatchesTerminology.into());
                    }
                    MatchesOperand::Uri(_) => return Err(AqlFeatureError::MatchesUri.into()),
                };
                Ok(Expr::Matches {
                    path: target,
                    values,
                    coercion,
                })
            }
        }
    }

    fn lower_compare_operand(&self, op: &CompareOperand) -> Result<Operand, AqlError> {
        match op {
            CompareOperand::Path(p) => Ok(Operand::Path(analyze_path(p, &self.bindings)?)),
            CompareOperand::Function(f) => self.lower_call(f),
        }
    }

    fn lower_terminal(&self, t: &Terminal) -> Result<Operand, AqlError> {
        match t {
            Terminal::Primitive(p) => Ok(Operand::Literal(typed_lit(p))),
            Terminal::Parameter(p) => Ok(Operand::Param(param_name(p))),
            Terminal::Path(p) => Ok(Operand::Path(analyze_path(p, &self.bindings)?)),
            Terminal::Function(f) => self.lower_call(f),
        }
    }

    /// A function call as an operand: the `LAST` extension's path, or a
    /// built-in function.
    fn lower_call(&self, call: &FunctionCall) -> Result<Operand, AqlError> {
        if let Some(target) = last_attestation(call, &self.bindings)? {
            return Ok(Operand::Path(target));
        }
        let (func, args) = self.lower_function(call)?;
        Ok(Operand::Function { func, args })
    }

    fn lower_function(
        &self,
        call: &FunctionCall,
    ) -> Result<(BuiltinFunction, Vec<Operand>), AqlError> {
        match call {
            FunctionCall::Terminology(_) => Err(AqlFeatureError::TerminologyFunction.into()),
            FunctionCall::Other { name, .. } => {
                Err(AqlFeatureError::UnsupportedFunction(name.clone()).into())
            }
            FunctionCall::Builtin { function, args, .. } => {
                let func = *function;
                check_function_arity(func, args.len())?;
                let args = args
                    .iter()
                    .map(|a| {
                        let arg = self.lower_terminal(a)?;
                        Ok(match func {
                            BuiltinFunction::String(_) => read_as_text(arg),
                            _ => arg,
                        })
                    })
                    .collect::<Result<Vec<_>, AqlError>>()?;
                Ok((func, args))
            }
        }
    }

    // ── ORDER BY ──────────────────────────────────────────────────────────────

    fn lower_order_by(&self, o: &OrderByExpr) -> Result<OrderKey, AqlError> {
        Ok(OrderKey {
            path: analyze_path(&o.path, &self.bindings)?,
            ascending: !matches!(o.order, Some(SortOrder::Descending)),
        })
    }
}

/// LIMIT / TOP resolution: `TOP n` maps to `LIMIT n`; combining the two is
/// rejected (QUERY §Query structure/LIMIT).
pub(crate) fn lower_limit(
    query: &SelectQuery,
) -> Result<(Option<i64>, Option<i64>, bool), AqlError> {
    let (limit, offset, limit_is_top) = match (&query.select.top, &query.limit) {
        (Some(_), Some(_)) => return Err(AqlFeatureError::TopWithLimit.into()),
        (Some(top), None) => {
            // `TOP n [FORWARD]` maps to `LIMIT n`; the deprecated BACKWARD
            // direction is a typed reject carrying the spec's own rewrite
            // guidance (QUERY §SELECT/TOP deprecation note) — never a silent
            // first-n answer.
            if top.direction == Some(TopDirection::Backward) {
                return Err(AqlFeatureError::TopBackward(top.count).into());
            }
            (Some(top.count), None, true)
        }
        (None, Some(limit)) => (Some(limit.limit), limit.offset, false),
        (None, None) => (None, None, false),
    };
    // `row_count` minimum is 1; `offset` minimum is 0 (QUERY master03
    // §LIMIT/Syntax).
    if let Some(l) = limit
        && l < 1
    {
        return Err(AnalysisError::PagingBounds {
            clause: "LIMIT",
            value: l,
            minimum: 1,
        }
        .into());
    }
    if let Some(o) = offset
        && o < 0
    {
        return Err(AnalysisError::PagingBounds {
            clause: "OFFSET",
            value: o,
            minimum: 0,
        }
        .into());
    }
    Ok((limit, offset, limit_is_top))
}

/// The human label of a leaf type SUM/AVG cannot aggregate, or `None` when
/// the target is numerically aggregable.
fn non_numeric_leaf(target: &PathTarget) -> Option<&'static str> {
    let leaf = match target {
        PathTarget::Data(leaf)
        | PathTarget::EhrStatus(leaf)
        | PathTarget::Attestations { leaf, .. } => leaf,
        PathTarget::Version { .. } | PathTarget::Ehr { .. } => return Some("version/EHR metadata"),
    };
    let ordinal = |t: &String| matches!(t.as_str(), "DV_ORDINAL" | "DV_SCALE");
    match leaf.coercion {
        // NOTE: RM `data_types` §DV_AMOUNT defines `+` on amounts only, so an ordinal
        // or scale, ordered by its value, is no SUM or AVG input.
        Coercion::Magnitude if !leaf.types.is_empty() && leaf.types.names().iter().all(ordinal) => {
            Some("an ordinal or scale value")
        }
        Coercion::Magnitude | Coercion::Raw => None,
        Coercion::Text => Some("a textual value"),
        Coercion::Temporal => Some("a temporal value"),
        Coercion::Boolean => Some("a boolean value"),
    }
}

/// Built-in function arity (QUERY master03 §Functions): reject a call whose
/// argument count is outside the declared signature.
fn check_function_arity(func: BuiltinFunction, got: usize) -> Result<(), AqlError> {
    let (expected, ok): (&'static str, bool) = match func {
        BuiltinFunction::String(f) => match f {
            StringFunction::Length => ("1", got == 1),
            StringFunction::Substring => ("2 or 3", got == 2 || got == 3),
            StringFunction::Position | StringFunction::Contains => ("2", got == 2),
            StringFunction::Concat => ("at least 1", got >= 1),
            StringFunction::ConcatWs => ("at least 2", got >= 2),
        },
        BuiltinFunction::Numeric(f) => match f {
            NumericFunction::Abs | NumericFunction::Ceil | NumericFunction::Floor => {
                ("1", got == 1)
            }
            NumericFunction::Round => ("1 or 2", got == 1 || got == 2),
            NumericFunction::Mod => ("2", got == 2),
        },
        BuiltinFunction::DateTime(
            DateTimeFunction::CurrentDate
            | DateTimeFunction::CurrentTime
            | DateTimeFunction::CurrentDateTime
            | DateTimeFunction::Now
            | DateTimeFunction::CurrentTimezone,
        ) => ("0", got == 0),
    };
    if ok {
        Ok(())
    } else {
        Err(AnalysisError::FunctionArity {
            func: func.as_str(),
            expected,
            got,
        }
        .into())
    }
}

fn bind_from_value_item(item: &ValueListItem) -> Result<Bind, AqlError> {
    match item {
        ValueListItem::Primitive(p) => Ok(Bind::Literal(typed_lit(p))),
        ValueListItem::Parameter(p) => Ok(Bind::Param(param_name(p))),
        ValueListItem::Terminology(_) => Err(AqlFeatureError::MatchesTerminology.into()),
    }
}
