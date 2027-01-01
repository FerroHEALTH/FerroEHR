// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Query execution requests and outcomes.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 5): AQL result rows are arbitrary \
              projections by specification (QUERY 1.1)"
)]

use std::collections::BTreeMap;

use serde_json::Value;

use crate::ids::EhrId;

/// A normalized AQL query request: the paging window, the EHR scope, and the
/// `$parameter` bindings.
///
/// It carries `query_parameters` (JSON [`Value`]s — the ITS-REST wire binds
/// typed parameters), `row_offset` / `rows_to_fetch`, and `ehr_ids`.
///
/// The formalism is fixed to AQL — another formalism is rejected typed.
#[derive(Debug, Clone, Default)]
pub struct AqlQueryRequest {
    /// The specific EHRs to run the query on. Empty = unscoped: the query runs
    /// over every EHR whose status has `is_queryable` set. The ITS-REST
    /// single `ehr_id` parameter is the one-element case. Error
    /// `ehr_id_does_not_exist` when a listed EHR does not exist.
    pub ehr_ids: Vec<EhrId>,
    /// Whether a non-empty [`Self::ehr_ids`] names the EHRs the caller targets
    /// or a subset of the population the population gate still applies to.
    pub ehr_scope_kind: crate::aql::sql::EhrScopeKind,
    /// `row_offset [0..1]` — "offset in query response rows to return …
    /// A zero or negative value means offset of zero."
    pub offset: Option<i64>,
    /// `rows_to_fetch [0..1]` — "number of query response rows to fetch …
    /// A zero or negative value means 'all'."
    pub fetch: Option<i64>,
    /// `query_parameters` — "Parameters to substitute in query … each tag
    /// must match a parameter name in the query" (`$name` binds, no `$`
    /// prefix).
    pub parameters: BTreeMap<String, Value>,
    /// The access evaluator's condition for the caller (`EHR_ACCESS`): the
    /// rows the query may read, applied to every EHR-anchored source whatever
    /// the query scopes or projects.
    pub ehr_access: QueryAccess,
    /// What the caller may read of the access log, which decides whether and
    /// how a query over `ACCESS_LOG_ENTRY` runs; the default refuses it. No
    /// openEHR spec governs AQL over the access log: our own design (#5131).
    pub log_standing: crate::access_log::view::LogStanding,
    /// Whether the caller is a person known by their `PERSON` alone who names
    /// no EHR: only the access log's entries about them are theirs to query, and
    /// only while no EHR here is theirs. Any other query of theirs is refused as
    /// one that names no EHR. No openEHR spec governs this: our own design.
    pub log_alone: bool,
    /// The caseload the request narrows the query to (the `caseload` and
    /// `caseload_roles` members); `None` for no narrowing.
    pub caseload: Option<crate::access_eval::caseload::Ask>,
    /// The templates whose COMPOSITIONs the caller's SMART `composition-`
    /// read scopes admit, which bound the rows of a clinical query beside
    /// the access evaluator's condition; every template outside a SMART
    /// request.
    pub composition_reads: crate::aql::sql::composition_reads::CompositionReads,
}

/// The access evaluator's condition an [`AqlQueryRequest`] applies
/// (`EHR_ACCESS`).
///
/// The running request's condition is judged only by a statement that reads
/// EHR data, so a query of the party domain depends on no read of the
/// settings store (#6110). No openEHR spec governs this: our own design.
#[derive(Debug, Clone, PartialEq)]
pub enum QueryAccess {
    /// The condition of the running request, judged when a clinical
    /// statement asks for it; unrestricted outside a request.
    OfRequest,
    /// This condition.
    Given(crate::access_eval::condition::AccessCondition),
}

impl Default for QueryAccess {
    fn default() -> Self {
        Self::Given(crate::access_eval::condition::AccessCondition::default())
    }
}

/// The outcome of an AQL execution.
///
/// Carries the assembled `RESULT_SET` (rendered as ITS-REST canonical JSON)
/// and what the access record of the execution names.
#[derive(Debug, Clone, Default)]
pub struct QueryOutcome {
    /// The `RESULT_SET` (canonical JSON) the adapter renders.
    pub result_set: crate::service::query::result_set::ResultSetDoc,
    /// The EHRs this execution actually SERVED, each with its served-row count.
    ///
    /// This is what the caller was actually shown, after `LIMIT`, and it is
    /// what the access log records: a legal record of access must not name an
    /// EHR whose content was never disclosed.
    ///
    /// Empty when the plan carries no per-EHR breakdown
    /// (`crate::aql::sql::ACCESS_EHR_PREFIX` names those shapes).
    pub served_ehrs: Vec<(String, u64)>,
    /// How many rows this execution served — the access log's record of how
    /// much was disclosed, counted where the rows are rather than re-read from
    /// the assembled document.
    pub served_rows: u64,
    /// Whether the caller's access may have left out data the store holds, so no rows do not
    /// say that there are none ([`AccessCondition::may_leave_out`]).
    ///
    /// [`AccessCondition::may_leave_out`]: crate::access_eval::condition::AccessCondition::may_leave_out
    pub may_leave_out: bool,
    /// Whether the rows name no record they were read from: an aggregate that read none, or
    /// constants alone. Such rows say as little of what the store holds as no rows do.
    pub rows_name_no_record: bool,
    /// The distinct origins of the data the served rows came from (EHDS
    /// Annex II 3.2(e), #3212), capped; empty when no version row could be
    /// attributed (see `crate::aql::sql::ACCESS_EHR_PREFIX` for the shapes).
    pub served_origins: Vec<String>,
    /// The true number of distinct origins behind [`Self::served_origins`].
    pub origin_count: u64,
    /// What the statement touched, for the access record's category
    /// classification (EHDS Annex II 3.2(c), #3621): the identifiers of the
    /// served versions, or the query's positive constraints when the answer
    /// carries none. `None` when nothing was executed.
    pub accessed: Option<crate::system_log::categories::AccessedContent>,
    /// The identifiers of the versions served from each EHR in
    /// [`Self::served_ehrs`], keyed by EHR id, so each per-EHR access record
    /// is classified by what that EHR disclosed.
    pub served_ehr_content: BTreeMap<String, Vec<crate::system_log::categories::ContentIds>>,
    /// The demographic objects this execution served, by container id and
    /// class, each once: the parties and relationships its rows or its
    /// aggregate came from, which the access record names.
    ///
    /// A care relationship is recorded by its subject instead: here by the
    /// `PERSON` when it has no EHR, else in [`Self::served_ehrs`]. Empty for a
    /// `SELECT DISTINCT` that does not select the `uid` of each, and for a query joined to an EHR,
    /// whose subjects [`Self::served_ehrs`] names.
    pub served_parties: Vec<(uuid::Uuid, crate::access_log::member::PartyClass)>,
    /// Whether this execution served EHRs or parties, by its [`Self::domain`],
    /// that it does not name: a `SELECT DISTINCT` that does not select their
    /// ids, or an aggregate over more rows of parties than
    /// [`crate::aql::sql::MAX_NAMED_PARTIES`]. The access record says so.
    pub served_unnamed: bool,
    /// The storage domain the query read: the access record of a demographic
    /// query is filed under the demographic domain.
    pub domain: crate::aql::ir::QueryDomain,
    /// What holds of the whole record of the one EHR the request names, as its
    /// caller is told it; nothing for a query over several EHRs or none named.
    pub notices: crate::storage::ehr_repo::RecordNotices,
    /// The statement that ran, named by its stored name and the digest of its
    /// text, for the access log, which never carries the text.
    pub statement: Option<crate::system_log::event::QueryNaming>,
    /// Set when the query read the access log, which records it as a read of
    /// the log (the draft's recording rule 4) rather than an access to EHR
    /// data.
    pub log_read: Option<LogRead>,
}

/// A query's read of the access log, as its access-log entry names it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogRead {
    /// The EHR whose log was read: the person's own, or the one EHR every
    /// served entry is about; `None` for a read across EHRs.
    pub ehr_id: Option<String>,
}

impl QueryOutcome {
    /// An outcome with no collected attributes.
    #[must_use]
    pub fn plain(result_set: crate::service::query::result_set::ResultSetDoc) -> Self {
        Self {
            result_set,
            served_ehrs: Vec::new(),
            served_rows: 0,
            may_leave_out: true,
            rows_name_no_record: false,
            served_origins: Vec::new(),
            origin_count: 0,
            accessed: None,
            served_ehr_content: BTreeMap::new(),
            served_parties: Vec::new(),
            served_unnamed: false,
            domain: crate::aql::ir::QueryDomain::Clinical,
            notices: crate::storage::ehr_repo::RecordNotices::default(),
            statement: None,
            log_read: None,
        }
    }

    /// Whether the answer reads as a record that holds nothing, while the caller's access may
    /// have left out what it holds.
    #[must_use]
    pub fn may_hide_a_record(&self) -> bool {
        self.may_leave_out && (self.served_rows == 0 || self.rows_name_no_record)
    }

    /// The outcome with the statement that ran named: the AQL text `aql` by
    /// its digest, under the stored-query name `name` when it has one.
    #[must_use]
    pub fn naming(
        mut self,
        aql: &str,
        name: Option<&openehr_its::rest::stored_query::QualifiedQueryName>,
    ) -> Self {
        self.statement = Some(crate::system_log::event::QueryNaming::of(
            "AQL",
            aql,
            name.map(ToString::to_string),
        ));
        self
    }
}
