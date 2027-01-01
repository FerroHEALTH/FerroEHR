// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Ad-hoc + stored AQL execution,
//! and the orchestration behind it: parse → plan → execute → assemble the
//! ITS-REST 1.1.0 `RESULT_SET`, the paging composition, the `ehr_ids`
//! resolution, and the per-query execution budget.
//!
//! Paging (ITS-REST QUERY `Request.md`): `fetch` is the page size and "cannot
//! be combined with AQL-`TOP`" (the one prohibited pairing); `offset` is the
//! 0-based start row. REST paging composes OVER the AQL `LIMIT`/`OFFSET`
//! window — the page is cut out of the AQL-shaped result set.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 5): AQL result rows are arbitrary \
              projections by specification (QUERY 1.1)"
)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::ids::EhrId;
use serde_json::Value;

use openehr_query::parser::parse_str;

use crate::access_eval::condition::{AccessCondition, current};
use crate::access_eval::procedure::Outcome;
use crate::aql;
use crate::aql::error::{AqlError, ExecError};
use crate::aql::ir::{Params, QueryDomain, QueryIr};
use crate::aql::sql::SqlCtx;
use crate::aql::sql::readers::PolicyParties;
use crate::error::refusal::{Missing, Refusal, Refused};
use crate::error::{ErrorChain, ServiceError};
use crate::service::FerroEhrService;
use crate::service::demographic::care_query::QueryCare;
use crate::service::query::request::{AqlQueryRequest, QueryOutcome};
use crate::storage::ehr_repo::RecordNotices;
use crate::storage::error::StorageError;
use crate::system_log::categories::{AccessedContent, ContentIds};

use openehr_its::rest::stored_query::{QualifiedQueryName, VersionPattern};

use super::budget::{apply_result_ceiling, compose_paging};
use super::plan_cache::Plan;
use super::result_set::{build_params, result_set_json, substitute_params};

impl FerroEhrService {
    /// `execute_stored_query` — execute a query stored in the definition
    /// service by its qualified name, at the highest version `version`
    /// selects or the latest when absent.
    ///
    /// # Errors
    ///
    /// - no matching stored query, or a stored record with no query text →
    ///   the definition-store error / exception;
    /// - otherwise exactly the [`FerroEhrService::execute_aql`] failure
    ///   conditions (the stored text executes identically).
    pub async fn execute_stored_query(
        &self,
        qualified_query_name: QualifiedQueryName,
        version: Option<VersionPattern>,
        request: AqlQueryRequest,
    ) -> Result<QueryOutcome, ServiceError> {
        // The stored AQL text resolves through the DEFINITION store by
        // exact/partial SEMVER, or the latest; the AQL statement reads the
        // policy and definition revisions, so this lookup reads none (#6837).
        let stored = self
            .get_stored_query(&qualified_query_name, version.as_ref(), false)
            .await?;
        let aql = stored
            .get("q")
            .and_then(Value::as_str)
            .ok_or_else(|| ServiceError::fault("the stored query has no query text"))?
            .to_owned();
        self.execute_aql(&aql, Some(&qualified_query_name), &request)
            .await
    }

    /// Parse, plan, execute and assemble an AQL query
    /// into an ITS-REST `RESULT_SET`; `name` is the stored-query name for the
    /// result metadata (`None` for an ad-hoc query).
    ///
    /// Emits `aql_query_duration_seconds{phase}` for `plan` and `execute`, each
    /// recorded only when its phase completes, and `aql_queries_total{outcome}`
    /// exactly once per call, every failure arm counted on its way out.
    ///
    /// # Errors
    ///
    /// - a query that does not parse, an unsupported AQL construct, a path/
    ///   typing error, an unbound `$parameter`, a REST-vs-AQL paging
    ///   collision, or a malformed `ehr_id` → precondition (`400`);
    /// - a listed EHR that does not exist → `404`;
    /// - a whole-object projection that would serve a stored version body the
    ///   active `spec_profile` cannot express → conflict (`409`), our own
    ///   extension (`crate::versioning::profile::gate_result_bodies`);
    /// - an execution-budget overrun → [`ServiceError::Timeout`] (`408`);
    /// - a database or assembly failure → a server fault.
    pub async fn execute_aql(
        &self,
        aql: &str,
        name: Option<&QualifiedQueryName>,
        request: &AqlQueryRequest,
    ) -> Result<QueryOutcome, ServiceError> {
        let plan_start = Instant::now();
        let params = build_params(request);
        // The IR is a pure function of the query text — parameter values,
        // paging and scope all bind downstream — so a cached plan serves every
        // caller of the same text correctly.
        let planned = self.plan_query(aql, &params).await.inspect(|_| {
            record_phase("plan", plan_start);
        });
        let outcome = match planned {
            Ok(Planned::Single(_) | Planned::Joined(_)) if request.log_alone => {
                Err(Failure::analysis(names_no_ehr()))
            }
            Ok(planned) if let Some(refused) = planned.refused(request, &params) => Err(refused),
            Ok(Planned::Single(plan)) => {
                self.execute_single(&plan, aql, name, request, &params)
                    .await
            }
            Ok(Planned::AccessLog(plan)) => {
                refuse_unread_ehr_id(&[&plan.params], request).map_err(|failure| *failure.error)?;
                let exec_start = Instant::now();
                let outcome =
                    Box::pin(self.execute_access_log(&plan, aql, name, request, &params)).await;
                outcome.inspect(|_| record_phase("execute", exec_start))
            }
            Ok(Planned::Joined(plan)) => {
                let exec_start = Instant::now();
                let joined = super::join::JoinRequest {
                    aql,
                    name,
                    request,
                    plan: &plan,
                    params: &params,
                };
                let outcome = self.execute_joined(&joined).await;
                outcome.inspect(|_| record_phase("execute", exec_start))
            }
            Err(failure) => Err(failure),
        };
        let label = match &outcome {
            Ok(_) => "ok",
            Err(failure) => failure.outcome,
        };
        count_query(label);
        outcome
            .map(|outcome| outcome.naming(aql, name))
            .map_err(|failure| *failure.error)
    }

    /// Whether a query of `domain` reads the policy revisions through the
    /// clinical door.
    async fn query_door(&self, domain: QueryDomain) -> Result<bool, Failure> {
        // NOTE: our own design (#6320), a demographic query confirms the policy copies through
        // the clinical door where the two domains share a database.
        match domain {
            QueryDomain::Clinical => Ok(false),
            QueryDomain::Demographic => self
                .clinical_door_open()
                .await
                .map_err(|error| Failure::analysis(error.into())),
        }
    }

    /// The pool a query of `domain` runs on: a demographic query runs the
    /// same SQL on the party pool, whose `search_path` names the `party` schema.
    fn query_pool(&self, domain: QueryDomain) -> &sqlx::PgPool {
        match domain {
            QueryDomain::Clinical => &self.pool,
            QueryDomain::Demographic => &self.demographic_pool,
        }
    }

    /// Execute a planned single-domain query and assemble its `RESULT_SET`,
    /// every failure carrying its `aql_queries_total{outcome}` label.
    async fn execute_single(
        &self,
        plan: &Plan,
        aql: &str,
        name: Option<&QualifiedQueryName>,
        request: &AqlQueryRequest,
        params: &Params,
    ) -> Result<QueryOutcome, Failure> {
        let ir = &plan.ir;
        refuse_unread_ehr_id(&[&ir.params], request)?;
        refuse_scoped_parties(ir, request)?;
        let (limit, offset) = compose_paging(ir.limit, ir.offset, ir.limit_is_top, request)?;
        let bounds = apply_result_ceiling(limit, self.query_result_ceiling)?;
        // Multi-EHR scoping (`ehr_ids: List<UUID>`): an absent id raises
        // `ehr_id_does_not_exist`.
        let notices = match (request.ehr_scope_kind, request.ehr_ids.as_slice()) {
            (aql::sql::EhrScopeKind::Named, [named]) => self.check_named_ehr(*named).await?,
            (_, ids) => {
                self.check_ehr_ids(ids).await?;
                RecordNotices::default()
            }
        };
        let pinned = pinned_ehrs(ir, params, request);
        let mut ehr_access = Box::pin(self.domain_condition(ir.domain, request, pinned.as_deref()))
            .await
            .map_err(Failure::analysis)?;
        // The stored specialisation graph an archetype predicate widens a
        // parent query through (BASE Artefact Identification
        // §Supporting Archetype-based Querying): resolved here, once per execution,
        // because SQL building is synchronous.
        let archetype_lineage = self.archetype_lineage().await.map_err(Failure::analysis)?;
        let (own_records, caseload) = Box::pin(self.own_and_caseload(ir.domain, request))
            .await
            .map_err(Failure::analysis)?;
        let door = self.query_door(ir.domain).await?;
        let mut care = Box::pin(self.query_care(ir))
            .await
            .map_err(Failure::analysis)?;
        let exec_start = Instant::now();
        let mut rejudge = super::stale::Rejudge::default();
        let mut result = loop {
            let access_settings = Box::pin(self.domain_readers(ir.domain, &ehr_access))
                .await
                .map_err(Failure::analysis)?;
            let ctx = SqlCtx {
                ehr_ids: request.ehr_ids.clone(),
                ehr_scope_kind: request.ehr_scope_kind,
                ehr_access: ehr_access.clone(),
                limit: bounds.limit,
                offset,
                archetype_lineage: Arc::clone(&archetype_lineage),
                policy_parties: PolicyParties::of_request(&self.binding),
                access_settings,
                own_records: own_records.clone(),
                caseload: caseload.clone(),
                care_relationships: care.gate(),
                composition_reads: request.composition_reads.clone(),
            };
            // `[record.query] timeout` bounds the DB execution so an over-long query is
            // `408` rather than hanging to the global request timeout.
            let run = crate::policy_register::observed::through_clinical_door(
                door,
                aql::exec::execute(
                    self.query_pool(ir.domain),
                    ir,
                    plan.shapes.as_ref(),
                    params,
                    &ctx,
                    self.spec_profile,
                ),
            );
            match self.within_budget(run).await? {
                Ok(result) if !self.care_refused(&mut care, &result).await? => break result,
                Ok(_) => {}
                // NOTE: our own design (#5794), a verdict judged on a stale copy is judged again,
                // or the query is refused; it never answers fewer rows.
                Err(e) => match e.stale_copy() {
                    Some(copy) => {
                        ehr_access = Box::pin(self.judged_again(
                            copy,
                            &request.ehr_access,
                            pinned.as_deref(),
                            &ehr_access,
                            &mut rejudge,
                        ))
                        .await
                        .map_err(Failure::exec_refused)?;
                    }
                    None => return Err(Failure::exec(e)),
                },
            }
        };
        record_phase("execute", exec_start);
        bounds.refuse_past_ceiling(result.rows.len())?;
        name_the_pinned(pinned.as_deref(), &mut result);
        read_pinned(&ehr_access, &result);
        Box::pin(self.settle_served(ir, &mut result))
            .await
            .map_err(Failure::analysis)?;

        // `_executed_aql` carries the parameter-SUBSTITUTED text; `q` keeps
        // the original query as submitted.
        let executed = substitute_params(aql, params);
        let served_rows = u64::try_from(result.rows.len()).unwrap_or(u64::MAX);
        let served_ehrs = Box::pin(self.served_ehr_list(&result, request)).await?;
        let ehrs_unnamed = result.ehrs_unnamed;
        let rows_name_no_record =
            ir.selects_constants() || (ir.aggregates() && result.served_ehrs.is_empty());
        let served = result.served_objects.take().unwrap_or_default();
        let served_origins = result.served_origins.clone();
        let origin_count = result.origin_count;
        let (accessed, served_ehr_content) = accessed_content(&result);
        let mut outcome = QueryOutcome::plain(result_set_json(aql, &executed, name, result));
        outcome.served_ehrs = served_ehrs;
        outcome.served_rows = served_rows;
        outcome.may_leave_out = ehr_access.may_leave_out();
        outcome.rows_name_no_record = rows_name_no_record;
        outcome.served_origins = served_origins;
        outcome.origin_count = origin_count;
        outcome.accessed = Some(accessed);
        outcome.served_ehr_content = served_ehr_content;
        outcome.domain = ir.domain;
        outcome.notices = notices;
        outcome.served_unnamed = served.unnamed || ehrs_unnamed;
        care.record(&mut outcome, served.named.as_deref());
        Ok(outcome)
    }

    /// Whether `result` served a care relationship the request may not read,
    /// so its statement runs again without it ([`Self::judge_served`]).
    async fn care_refused(
        &self,
        care: &mut QueryCare,
        result: &aql::exec::QueryResult,
    ) -> Result<bool, Failure> {
        // NOTE: draft access control, ITS-REST Resources, Care Relationships, a statement that
        // served a care relationship the request may not read runs again without it (#7223).
        let served = result.served_objects.as_ref();
        let served = served.and_then(|served| served.named.as_deref());
        Box::pin(self.judge_served(care, served))
            .await
            .map_err(Failure::analysis)
    }

    /// The EHRs `result` served, each with its served-row count, and each
    /// EHR the named scope of `request` names that its rows did not
    /// ([`Self::add_named_ehrs`]).
    async fn served_ehr_list(
        &self,
        result: &aql::exec::QueryResult,
        request: &AqlQueryRequest,
    ) -> Result<Vec<(String, u64)>, Failure> {
        let mut served_ehrs = result
            .served_ehrs
            .iter()
            .map(|(ehr, count)| (ehr.to_string(), *count))
            .collect();
        if request.ehr_scope_kind == aql::sql::EhrScopeKind::Named {
            Box::pin(self.add_named_ehrs(&request.ehr_ids, &mut served_ehrs))
                .await
                .map_err(Failure::analysis)?;
        }
        Ok(served_ehrs)
    }

    /// Parse, terminology-expand, and lower `aql` into a typed [`QueryIr`],
    /// reusing a cached plan on a repeat of the same query text. `params` is
    /// validated present against the (cached or fresh) plan on every call —
    /// the values themselves bind later at SQL-build time, so the cached plan
    /// is independent of them.
    ///
    /// A plan whose `matches` operands were resolved through the terminology
    /// service is not cached, the resolution being free to differ on a later
    /// execution (QUERY master03 §TERMINOLOGY), so such a query always re-parses
    /// and re-expands. A query that joins a demographic root to its EHR is cut
    /// into its two halves ([`aql::join::split`]) and not cached either: each
    /// half is lowered when it runs.
    ///
    /// # Errors
    ///
    /// [`Failure`] on: unparseable AQL (precondition), a terminology
    /// expansion / lowering / parameter-binding [`AqlError`] (mapped by
    /// [`map_plan_error`], labelled by [`outcome_of`]).
    pub(super) async fn plan_query(&self, aql: &str, params: &Params) -> Result<Planned, Failure> {
        // Cache hit: the plan is request-independent, but the caller's
        // bindings still must satisfy it.
        if let Some(plan) = self.plan_cache.get(aql).await {
            aql::check_params(&plan.ir, params).map_err(Failure::plan)?;
            return Ok(Planned::Single(plan));
        }
        // Miss: full parse → terminology expansion → lowering.
        let mut ast = parse_str(aql).map_err(|e| {
            let hint = aql::error::grammar_hint(&e);
            let message = format!("invalid AQL: {}{hint}", ErrorChain::new(&e));
            Failure::analysis(ServiceError::bad_request(message, e))
        })?;
        // A query over the access log stands apart from the clinical engine and its
        // cache: it reads the log's own store under the log's own access control.
        if let Some(plan) = aql::access_log::plan(&ast).map_err(Failure::plan)? {
            plan.check_params(params).map_err(Failure::plan)?;
            return Ok(Planned::AccessLog(Box::new(plan)));
        }
        // Semantic-analysis pre-pass: resolve every `TERMINOLOGY('expand', …)`
        // used in a `matches` operand through the terminology-service seam
        // and merge the codes into the value list, before planning
        // (QUERY master03 lines 756–759).
        let expanded = aql::terminology::expand_matches(&mut ast, self)
            .await
            .map_err(Failure::plan)?;
        if let Some(plan) = aql::join::split(&ast).map_err(Failure::plan)? {
            return Ok(Planned::Joined(Box::new(plan)));
        }
        let ir = aql::lower_query(&ast, self.spec_profile).map_err(Failure::plan)?;
        // Cache only terminology-free plans (a resolved expansion may change).
        let plan = if expanded {
            Arc::new(Plan::once(ir))
        } else {
            let plan = Arc::new(Plan::cached(ir));
            self.plan_cache
                .insert(aql.to_owned(), Arc::clone(&plan))
                .await;
            plan
        };
        aql::check_params(&plan.ir, params).map_err(Failure::plan)?;
        Ok(Planned::Single(plan))
    }

    /// Check that every EHR the request scopes exists. An empty list scopes
    /// nothing (the population gate over `is_queryable` EHRs applies).
    ///
    /// # Errors
    ///
    /// [`Failure`] (all labelled `analysis_error`) on a database fault during
    /// the existence check (exception), or a listed EHR that does not exist
    /// (`ehr_id_does_not_exist`).
    pub(super) async fn check_ehr_ids(&self, ids: &[EhrId]) -> Result<(), Failure> {
        if ids.is_empty() {
            return Ok(());
        }
        // Verify existence in one round-trip and report the first absent id, as
        // a set: a cohort names 100 000 EHRs and a probe per id is quadratic (#3159).
        let present = self.visible_ehr_ids(ids).await.map_err(Failure::analysis)?;
        ids.iter()
            .find(|id| !present.contains(&id.0))
            .map_or(Ok(()), |missing| Err(no_such_ehr(*missing)))
    }

    /// Checks that the one EHR the request names exists, and answers what the caller is told of
    /// its whole record, read with that check (#8896).
    ///
    /// # Errors
    /// As [`Self::check_ehr_ids`].
    async fn check_named_ehr(&self, ehr_id: EhrId) -> Result<RecordNotices, Failure> {
        self.named_ehr_notices(ehr_id)
            .await
            .map_err(Failure::analysis)?
            .ok_or_else(|| no_such_ehr(ehr_id))
    }
}

/// The refusal of a query that names the EHR `missing`, which does not exist for its caller.
fn no_such_ehr(missing: EhrId) -> Failure {
    Failure::analysis(ServiceError::not_found(
        Missing::Ehr,
        format!("no EHR with id {missing}"),
    ))
}

/// The refusal of a query of EHR or party data by a person who names no EHR,
/// noted for the access record as the evaluator's own
/// ([`crate::access_eval::condition::RequestAccess::judge_unnamed`]).
fn names_no_ehr() -> ServiceError {
    use openehr_rm::draft::access_control::terminology::{self, Term as _};
    let access = current();
    let code = match access.as_ref().map(|access| access.judge_unnamed()) {
        Some(Outcome::Refused(code) | Outcome::Absent(code)) => code,
        Some(Outcome::Admit) | None => terminology::Refusal::NotSubject,
    };
    let legal_grounds = access.map_or_else(Vec::new, |access| access.refusal_grounds(None));
    ServiceError::refused(
        Refused {
            code,
            legal_grounds,
        },
        format!(
            "access denied: {}: the query names no EHR, and without one a person queries the \
             access log alone",
            code.code()
        ),
    )
}

/// Refuses an EHR scope on a demographic query.
///
/// Such a query reads no EHR, and ignoring the scope would answer rows the
/// caller asked to exclude. No openEHR spec governs AQL over a demographic
/// repository: our own design.
///
/// # Errors
/// `precondition` (`400`) for a demographic query whose request names an EHR.
fn refuse_scoped_parties(ir: &QueryIr, request: &AqlQueryRequest) -> Result<(), Failure> {
    if ir.domain == QueryDomain::Demographic && !request.ehr_ids.is_empty() {
        return Err(Failure::analysis(ServiceError::precondition(
            "a query rooted at a demographic class reads no EHR, so an `ehr_id` scope \
             cannot apply to it; send the query without one"
                .to_owned(),
        )));
    }
    Ok(())
}

/// Names whose rows `result` holds where a `SELECT DISTINCT` does not: the one
/// EHR it is `pinned` to. Several are the scope of the request, whose every EHR
/// its access record names ([`FerroEhrService::add_named_ehrs`]).
fn name_the_pinned(pinned: Option<&[EhrId]>, result: &mut aql::exec::QueryResult) {
    let Some(pinned) = pinned.filter(|_| result.ehrs_unnamed) else {
        return;
    };
    if let [ehr] = pinned {
        let rows = u64::try_from(result.rows.len()).unwrap_or(u64::MAX);
        result.served_ehrs = vec![(ehr.0, rows)];
        result.settled_ehrs = vec![ehr.0];
    }
    result.ehrs_unnamed = false;
}

/// Notes the pinned EHR's revision as read in the store when the statement
/// served rows of it: the statement checked that revision against the
/// store's ([`crate::aql::sql`], #5589), so its access record names the
/// subject that revision names.
fn read_pinned(condition: &AccessCondition, result: &aql::exec::QueryResult) {
    if let (Some(access), Some(pinned)) = (current(), condition.pinned())
        && result.served_ehrs.iter().any(|(ehr, _)| *ehr == pinned.ehr)
    {
        access.read_in_store(EhrId(pinned.ehr), &pinned.revision);
    }
}

/// The EHRs every row of `ir` belongs to: those the request names as its
/// scope, or the one the query's own text pins its `EHR` source to; `None`
/// when the query may read any EHR (#5699).
fn pinned_ehrs(ir: &QueryIr, params: &Params, request: &AqlQueryRequest) -> Option<Vec<EhrId>> {
    if request.ehr_scope_kind == aql::sql::EhrScopeKind::Named && !request.ehr_ids.is_empty() {
        return Some(request.ehr_ids.clone());
    }
    // NOTE: our own design, a pin that names no UUID matches no EHR, so the query reads none.
    aql::sql::one_ehr::pinned_ehr(ir, params)
        .map(|id| id.parse::<uuid::Uuid>().map(EhrId).into_iter().collect())
}

/// A planned query: one statement, or the two halves of a query that joins a
/// demographic root to its EHR.
pub(super) enum Planned {
    /// One single-domain statement.
    Single(Arc<Plan>),
    /// The party and clinical halves of a joined query.
    Joined(Box<aql::join::JoinPlan>),
    /// A query over the access log.
    AccessLog(Box<aql::access_log::LogPlan>),
}

/// What a statement touched, for the access record's category classification:
/// the identifiers of the served versions, or the query's positive constraints
/// when the answer carries none; and the identifiers per served EHR.
///
/// No openEHR spec governs access-log classification — our own design/extension
/// (EHDS Annex II 3.2(c), `docs/law/eu/ehds/text.html`).
pub(super) fn accessed_content(
    result: &aql::exec::QueryResult,
) -> (
    AccessedContent,
    std::collections::BTreeMap<String, Vec<ContentIds>>,
) {
    let mut overall = std::collections::BTreeSet::new();
    let mut per_ehr: std::collections::BTreeMap<String, Vec<ContentIds>> =
        std::collections::BTreeMap::new();
    for served in &result.served_content {
        let ids = ContentIds::of_kind(
            &served.kind,
            served.template_id.clone(),
            served.root_archetype.clone(),
        );
        if let Some(ehr_id) = served.ehr_id {
            per_ehr
                .entry(ehr_id.to_string())
                .or_default()
                .push(ids.clone());
        }
        overall.insert(ids);
    }
    let accessed = if overall.is_empty() {
        AccessedContent::Query(result.constraints.clone())
    } else {
        AccessedContent::Objects(overall.into_iter().collect())
    };
    (accessed, per_ehr)
}

/// A failed execution step carrying both the ITS-REST-mapped error and the
/// `aql_queries_total{outcome}` label to record for it — so the orchestration
/// can fail from any point (parse, terminology expansion, lowering, parameter
/// binding, paging, scoping, execution, scope collection) and the caller
/// counts + returns uniformly, exactly once.
pub(super) struct Failure {
    outcome: &'static str,
    pub(super) error: Box<ServiceError>,
}

impl Failure {
    /// A failure with the fixed `analysis_error` label (client preconditions
    /// and pre-execution service faults — the historical bookkeeping).
    pub(super) fn analysis(error: ServiceError) -> Self {
        Self {
            outcome: "analysis_error",
            error: Box::new(error),
        }
    }

    /// A planning-stage [`AqlError`] (terminology expansion, lowering,
    /// parameter binding) — labelled by [`outcome_of`], mapped by
    /// [`map_plan_error`].
    pub(super) fn plan(e: AqlError) -> Self {
        Self {
            outcome: outcome_of(&e),
            error: Box::new(map_plan_error(e)),
        }
    }

    /// An execution-stage [`AqlError`] — labelled by [`outcome_of`], mapped
    /// by [`map_exec_error`].
    pub(super) fn exec(e: AqlError) -> Self {
        Self {
            outcome: outcome_of(&e),
            error: Box::new(map_exec_error(e)),
        }
    }

    /// A query the service withheld after its execution: the access copy
    /// it was judged on stayed older than the store
    /// ([`ServiceError::AccessRefreshing`]).
    pub(super) fn exec_refused(error: ServiceError) -> Self {
        Self {
            outcome: "exec_error",
            error: Box::new(error),
        }
    }

    /// The execution-budget overrun, the wire's `408 Request Timeout`
    /// (`Requests_and_responses.md` §HTTP status codes).
    pub(super) fn timeout(budget: Duration) -> Self {
        Self {
            outcome: "exec_error",
            error: Box::new(ServiceError::Timeout(Refusal::new(
                (),
                format!(
                    "query execution exceeded the maximum time of {}ms; the server aborted \
                     the query",
                    budget.as_millis()
                ),
            ))),
        }
    }
}

/// The `aql_queries_total{outcome}` label for an [`AqlError`] (spec-silent
/// observability — our own design). Closed label set: `feature_rejected`,
/// `analysis_error`, `exec_error` (+ `ok`, recorded by the caller).
fn outcome_of(e: &AqlError) -> &'static str {
    match e {
        AqlError::Feature(_) => "feature_rejected",
        AqlError::Analysis(_) | AqlError::Sql(_) => "analysis_error",
        AqlError::Exec(_) => "exec_error",
    }
}

/// Increment `aql_queries_total{outcome}` — called exactly once per
/// [`FerroEhrService::execute_aql`] call.
fn count_query(outcome: &'static str) {
    crate::telemetry::metrics::metrics()
        .aql_queries
        .add(1, &[opentelemetry::KeyValue::new("outcome", outcome)]);
}

/// Record `aql_query_duration_seconds{phase}` for a completed phase.
fn record_phase(phase: &'static str, start: Instant) {
    crate::telemetry::metrics::metrics()
        .aql_query_duration
        .record(
            start.elapsed().as_secs_f64(),
            &[opentelemetry::KeyValue::new("phase", phase)],
        );
}

/// Map a planning error to an ITS-REST status: an unsupported feature, a
/// path/typing error, or an unrenderable construct all mean the query as
/// written cannot be served → `400 Bad Request` (ITS-REST `400_QUERY.yaml`).
fn map_plan_error(e: AqlError) -> ServiceError {
    match e {
        AqlError::Feature(_) | AqlError::Analysis(_) | AqlError::Sql(_) => {
            ServiceError::bad_request(e.to_string(), e)
        }
        AqlError::Exec(inner) => map_exec_error(inner.into()),
    }
}

const CAST_REFUSAL: &str = "a value in the query cannot be coerced to the type its predicate \
                            compares against (an invalid date/time or text representation); \
                            correct the value";

/// The refusal of a `SUM` or `AVG` over a whole data value that is no amount
/// (QUERY master03 §SUM, §AVG; RM `data_types` §`DV_AMOUNT`).
const NOT_AN_AMOUNT: &str = "SUM and AVG add numbers and amounts (DV_QUANTITY, DV_COUNT, \
                             DV_PROPORTION, DV_DURATION); the path selects another data value";

/// Maps an execution error: an assembly or terminology failure is a `500`
/// with the curated opaque message, a SQL-lowering failure a `400`, and a
/// driver failure is classified like every database leg
/// (`crate::storage::error::classify_sqlx`).
fn map_exec_error(e: AqlError) -> ServiceError {
    match e {
        // A data-exception the DRIVER raises here is a value of the query (a
        // literal or a bound `query_parameters` value) failing a text→type
        // cast (22007 / 22008 / 22P02), a number no `numeric` holds (22003) or a
        // text with a NUL (22021, 22P05; PostgreSQL Appendix A): a 400
        // naming the defect class, never an opaque 500.
        AqlError::Exec(ExecError::Database(db))
            if matches!(
                db.as_database_error()
                    .and_then(sqlx::error::DatabaseError::code)
                    .as_deref(),
                Some("22003" | "22007" | "22008" | "22021" | "22P02" | "22P05")
            ) =>
        {
            ServiceError::bad_request(CAST_REFUSAL, db)
        }
        // SQLSTATE `ZA003` (`ext/0002_baseline_value_functions.sql`): SUM or AVG met
        // a whole data value that is no amount, which the query asked for.
        AqlError::Exec(ExecError::Database(db))
            if db
                .as_database_error()
                .and_then(sqlx::error::DatabaseError::code)
                .as_deref()
                == Some("ZA003") =>
        {
            ServiceError::bad_request(NOT_AN_AMOUNT, db)
        }
        // Class 54 `program_limit_exceeded` (`54001` statement_too_complex,
        // PostgreSQL Appendix A) is the query's own shape outgrowing a database
        // limit, so it is the invalid input `400_Query` names, never a `500`.
        AqlError::Exec(ExecError::Database(db))
            if db
                .as_database_error()
                .and_then(sqlx::error::DatabaseError::code)
                .is_some_and(|code| code.starts_with("54")) =>
        {
            ServiceError::bad_request(
                "the query is too complex for the database to run; split it or \
                 write a long OR over one path as MATCHES {...}",
                db,
            )
        }
        // No connection could be obtained: no statement ran, so the request can
        // be repeated (`503` plus `Retry-After`).
        AqlError::Exec(ExecError::Acquire(e) | ExecError::Assembly(StorageError::Acquire(e))) => {
            crate::storage::error::classify_acquire(e)
        }
        AqlError::Exec(ExecError::Database(db)) => crate::storage::error::classify_sqlx(db),
        AqlError::Exec(ExecError::Assembly(a)) => {
            ServiceError::internal("assemble the RESULT_SET", a)
        }
        e @ AqlError::Exec(ExecError::Terminology(_)) => ServiceError::fault_caused(
            "the terminology service failed while the query was being planned",
            e,
        ),
        // The `spec_profile` refusal is already the `conflict` the resource
        // reads carry (→ `409`), so it crosses unchanged: same cause, same
        // status, same remedy, whichever route reached the stored body.
        AqlError::Exec(ExecError::Profile(e)) => e,
        AqlError::Exec(e @ ExecError::MissingColumnAlias { .. }) => {
            ServiceError::internal("bind a RESULT_SET column to its generated SQL alias", e)
        }
        AqlError::Exec(e @ ExecError::UnreadableParent { .. }) => {
            ServiceError::fault_naming(e.to_string(), e)
        }
        AqlError::Exec(e @ ExecError::UnrenderedType { .. }) => {
            ServiceError::internal("render a RESULT_SET column from its SQL type", e)
        }
        AqlError::Feature(_) | AqlError::Analysis(_) | AqlError::Sql(_) => {
            ServiceError::bad_request(e.to_string(), e)
        }
    }
}

impl From<AqlError> for ServiceError {
    /// An AQL-engine failure as a query execution reports it, classified: a
    /// connection that cannot be obtained is the `503` of
    /// [`ServiceError::Overloaded`], with `Retry-After`.
    fn from(e: AqlError) -> Self {
        map_exec_error(e)
    }
}

/// Refuses an `ehr_id` among the query parameters that none of `read`, the
/// names the query reads, holds, unless the request's scope is that one EHR.
///
/// ITS-REST `docs/query/Request.md` makes the members of `query_parameters` the
/// ones "to replace placeholder(s) within the query", so this one replaces
/// nothing the query holds.
///
/// NOTE: no openEHR text says what an unread parameter answers; our own design refuses this
/// one alone, and any other one stays unread.
///
/// # Errors
/// [`Failure`] with a `400`.
pub(super) fn refuse_unread_ehr_id(
    read: &[&[String]],
    request: &AqlQueryRequest,
) -> Result<(), Failure> {
    const NAME: &str = "ehr_id";
    let Some(named) = request.parameters.get(NAME) else {
        return Ok(());
    };
    let read = read.iter().copied().flatten().any(|name| name == NAME);
    let scoped = || {
        let named = named.as_str().and_then(|id| id.parse::<uuid::Uuid>().ok());
        named.is_some_and(|id| matches!(request.ehr_ids.as_slice(), [only] if only.0 == id))
    };
    if read || scoped() {
        return Ok(());
    }
    Err(Failure::analysis(ServiceError::precondition(
        "`query_parameters` holds an `ehr_id` that the query does not read as `$ehr_id`; to query \
         one EHR, send its id as the query parameter `ehr_id` or in the `openehr-ehr-id` header"
            .to_owned(),
    )))
}

#[cfg(test)]
#[path = "execute_tests.rs"]
mod tests;
