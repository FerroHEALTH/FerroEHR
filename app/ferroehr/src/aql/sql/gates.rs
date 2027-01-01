// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access gates of one query, read once when the builder starts: the
//! access evaluator's condition ([`super::access`]), which carries the EHDS
//! Art. 8 restriction, the Art. 10 opt-out and every other step of the
//! decision procedure, and the Art. 3(3) delay of the person's own access
//! (`docs/law/eu/ehds/text.html`), published for the request by
//! `crate::system_log::access_context`. No openEHR spec governs any of them:
//! our own design/extension.
//!
//! A demographic query by a caller who is no administrator also leaves out
//! every version of a party that ever had a policy version
//! ([`crate::party_binding::policy_mark`]), the rule the Demographic API read gate
//! applies (`party_binding::protect::check_read`). The commit that writes a
//! policy version marks the party's head row, nothing clears the mark, and
//! the predicate is one column of the head row every versioned-object source
//! reaches by its primary key ([`super::head::bind_head`]), so every root, an
//! `OR` branch's included, and every node a query reaches through `CONTAINS`
//! or a path, which belongs to its root's version, is covered; counts, paging
//! and aggregates see only what the caller may read. No openEHR spec governs
//! who reads a party, and QUERY master03 §FROM gives semantics to the clinical
//! repository only: our own design.
//!
//! The same head row carries the read rule of the `EHR_ACCESS` settings: an
//! `EHR_ACCESS` object contributes a row only when its EHR is one whose
//! settings the caller may read ([`super::readers::EhrAccessReaders`]), so a
//! restriction stays invisible to a provider (EHDS Art. 8) in every query
//! shape. Who reads the settings is our own design (#5508).
//!
//! The per-EHR gates hold for a clinical query only. The access-control
//! decision procedure decides "every access to an EHR" (the FerroEHR access
//! control draft, its decision procedure §Overview), and a party belongs to
//! no EHR, so a demographic query reads a party under the Demographic API's
//! rules: the policy-party mark and the Art. 3(3) delay, never the
//! evaluator's condition or the settings readers, whose relations the party
//! store does not hold (#6087). Our own design.

use sea_query::{Expr, ExprTrait as _};

use super::composition_reads::CompositionReads;
use super::expr::col;
use super::own_records::OwnRecords;
use super::readers::{CareRelationships, EhrAccessReaders, PolicyParties};
use super::stated::{ContentRow, Read};
use crate::access_eval::caseload::Caseload;
use crate::access_eval::condition::AccessCondition;
use crate::aql::ir::QueryDomain;
use crate::db::iden::{Ehr, VoHead};
use crate::storage::ehr_repo::unrestricted_status;

/// Which access gates hold for the query being built.
#[derive(Debug, Clone, Copy)]
pub(super) struct Gates<'a> {
    /// The access evaluator's condition: a row it does not admit contributes
    /// nothing. `None` for a demographic query, whose rows belong to no EHR.
    access: Option<&'a AccessCondition>,
    /// The Art. 3(3) delay: an object withheld from the person contributes no
    /// row.
    person_withheld: bool,
    /// Which parties a demographic query serves: a party whose head carries the
    /// policy mark, or one that is not the confined caller's own, contributes
    /// no row where this leaves it out. A clinical
    /// query reads no party, so it is [`PolicyParties::Served`] there.
    policy_parties: PolicyParties,
    /// The EHRs whose `EHR_ACCESS` objects contribute rows; `None` for a
    /// demographic query, which reads no `EHR_ACCESS`.
    access_settings: Option<&'a EhrAccessReaders>,
    /// The caller's own records by the party binding: an object of one of
    /// them withheld from the person contributes no row (#6108).
    own_records: Option<&'a OwnRecords>,
    /// The caseload the request narrows the query to: a row of an EHR
    /// outside it contributes nothing.
    caseload: Option<&'a Caseload>,
    /// The care relationships a demographic query rooted at
    /// `PARTY_RELATIONSHIP` may serve: every version of another container
    /// that ever named the `under_care_of` code contributes no row. `None`
    /// for a query that binds no `PARTY_RELATIONSHIP`.
    care: Option<&'a CareRelationships>,
    /// The templates whose COMPOSITIONs the caller's SMART scopes admit;
    /// `None` for a demographic query, whose rows belong to no EHR.
    composition_reads: Option<&'a CompositionReads>,
    /// Whether the head rows are those of the one EHR a pinned statement
    /// reads ([`super::Builder::named_table`]), so a pinned access condition
    /// states the EHR on the statement's `EHR` row alone (#7607).
    named: bool,
    /// Whether the head rows are those of one branch of an `OR` or a `NOT CONTAINS`,
    /// where the verdict alone refuses an EHR outside the caller's care.
    branch: bool,
}

impl<'a> Gates<'a> {
    /// The gates the current request publishes for a query of `domain`
    /// that reads the policy parties as `policy_parties` says, the
    /// `EHR_ACCESS` objects of the EHRs `access_settings` names, and the rows
    /// `access` admits.
    pub(super) fn current(
        domain: QueryDomain,
        policy_parties: PolicyParties,
        access_settings: &'a EhrAccessReaders,
        access: &'a AccessCondition,
        own_records: Option<&'a OwnRecords>,
        caseload: Option<&'a Caseload>,
    ) -> Self {
        use crate::system_log::access_context::access_delay_enforced;
        let clinical = domain == QueryDomain::Clinical;
        let person_withheld = access_delay_enforced();
        Self {
            access: clinical.then_some(access),
            person_withheld,
            own_records: own_records.filter(|_| clinical && !person_withheld),
            policy_parties: if clinical {
                PolicyParties::Served
            } else {
                policy_parties
            },
            access_settings: clinical.then_some(access_settings),
            caseload: caseload.filter(|_| clinical),
            care: None,
            composition_reads: None,
            named: false,
            branch: false,
        }
    }

    /// These gates, holding a clinical query to the templates `reads`
    /// admits.
    #[must_use]
    pub(super) fn with_composition_reads(self, reads: &'a CompositionReads) -> Self {
        Self {
            composition_reads: self.access.map(|_| reads),
            ..self
        }
    }

    /// Whether an `EHR` row no contained object decides is withheld: the
    /// caller's scopes do not admit every template.
    pub(super) fn withholds_bare_ehrs(self) -> bool {
        self.composition_reads.is_some_and(|reads| !reads.every())
    }

    /// These gates, holding a demographic query to the care relationships
    /// `care` lists when it binds a `PARTY_RELATIONSHIP`.
    #[must_use]
    pub(super) fn with_care(self, care: Option<&'a CareRelationships>) -> Self {
        Self { care, ..self }
    }

    /// These gates over the head rows of the one EHR a pinned statement
    /// reads.
    #[must_use]
    pub(super) fn of_named_rows(self) -> Self {
        Self {
            named: true,
            ..self
        }
    }

    /// These gates over the head rows of a branch of an `OR` or a `NOT CONTAINS`,
    /// read for one row of the statement at a time.
    #[must_use]
    pub(super) fn of_branch(self) -> Self {
        Self {
            branch: true,
            ..self
        }
    }

    /// The row of the content the predicates of [`Self::on_head`] read beside the
    /// head row `h`, for the statement to bind; `None` when they read none.
    pub(super) fn content_beside(self, h: &str, read: &Read) -> Option<ContentRow> {
        let by_content = self.composition_reads.is_some_and(|reads| !reads.every())
            || self.access.is_some_and(AccessCondition::reads_content)
            || self
                .caseload
                .is_some_and(|caseload| caseload.within.is_some());
        by_content.then(|| read.content(h)).flatten()
    }

    /// The predicates on the head row `h` of one versioned object, of which the
    /// query reads the version `read` names.
    pub(super) fn on_head(self, h: &str, read: &Read) -> Vec<Expr> {
        let mut predicates = Vec::new();
        // NOTE: draft access control, ITS-REST Resources, Care Relationships, a care
        // relationship the request may not read is left out of every answer (#7205).
        if let Some(care) = self.care {
            predicates.push(care_readable(care, h));
        }
        // NOTE: our own design, only an administrator reads any version of a marked party.
        if self.policy_parties != PolicyParties::Served {
            predicates.push(col(h, VoHead::PolicyPartyAt).is_null());
        }
        // NOTE: our own design, a caller confined to one record reads no party but their own.
        if let PolicyParties::Own(own) = self.policy_parties {
            predicates.push(own.map_or_else(
                || Expr::val(false),
                |own| col(h, VoHead::VoId).eq(Expr::val(own)),
            ));
        }
        // NOTE: master08 §Resource Scopes, our own design (#7406), a scope never widens access, so
        // an object of a template no `composition-` read scope admits contributes no row.
        if let Some(reads) = self.composition_reads.filter(|reads| !reads.every()) {
            predicates
                .push(read.stated(h, &|h| reads.on_head(h).unwrap_or_else(|| Expr::val(true))));
        }
        // NOTE: our own design (#5513), a row the access evaluator does not admit contributes none.
        if let Some(access) = self.access {
            // NOTE: our own design (#6074, #7607), the EHRs the condition bounds stay a
            // plain condition, which the planner finds the head rows by.
            let by_content = access.reads_content();
            let apart = self.branch || (by_content && !self.named && !matches!(read, Read::Latest));
            if self.branch {
                predicates.extend(super::access::confining(access, h));
            } else if apart {
                predicates.extend(super::access::bounding(access, h));
            }
            let on_head = |h: &str| {
                if apart {
                    super::access::verdict_on_head(access, h)
                } else if self.named {
                    super::access::on_named_head(access, h)
                } else {
                    super::access::on_head(access, h)
                }
            };
            if by_content {
                predicates.push(read.judged(h, &|h| on_head(h).unwrap_or_else(|| Expr::val(true))));
            } else {
                predicates.extend(on_head(h));
            }
        }
        // NOTE: EHDS Art. 3(3), an object withheld from the person contributes no row.
        if self.person_withheld {
            let until = col(h, VoHead::PersonWithheldUntil);
            predicates.push(until.clone().is_null().or(until.lte(Expr::cust("now()"))));
        } else if let Some(own) = self.own_records {
            // NOTE: EHDS Art. 3(3), on the caller's own record by the party binding an object
            // withheld from the person contributes no row; elsewhere it reads as before (#6108).
            let until = col(h, VoHead::PersonWithheldUntil);
            predicates.push(
                until
                    .clone()
                    .is_null()
                    .or(until.lte(Expr::cust("now()")))
                    .or(Expr::exists(own_record(own, col(h, VoHead::EhrId))).not()),
            );
        }
        // NOTE: draft access control, Queries and the Caseload, a row of an EHR outside the
        // request's caseload contributes none, inside the one statement (#6056).
        if let Some(caseload) = self.caseload {
            predicates.push(super::caseload::in_caseload(
                &caseload.reach,
                col(h, VoHead::EhrId),
            ));
            // NOTE: draft access control, Queries and the Caseload, `caseload_episodes`
            // narrows each EHR to the data of its episodes, the unplaced and the shared (#6415).
            if let Some(within) = &caseload.within {
                predicates.push(read.judged(h, &|h| super::access::item_pred(within, h)));
            }
        }
        // NOTE: EHDS Art. 8, an EHR_ACCESS whose settings the caller may not read
        // contributes no row, so a restriction stays invisible (our own design).
        let other_kind = || col(h, VoHead::Kind).ne(super::literal::own("EHR_ACCESS"));
        match self.access_settings {
            Some(EhrAccessReaders::Only(keepers)) => {
                predicates.push(if keepers.groups.is_empty() {
                    other_kind()
                } else {
                    other_kind()
                        .or(super::access::keeper_reads(keepers, h)
                            .and(super::access::unexcluded(h)))
                });
            }
            // NOTE: draft access control decision procedure, Reading and Writing the Settings,
            // only the controller reads an EHR_ACCESS whose settings hold exclusions (#6077).
            Some(EhrAccessReaders::Unexcluded | EhrAccessReaders::UnexcludedWithoutMarking) => {
                predicates.push(other_kind().or(super::access::unexcluded(h)));
            }
            Some(EhrAccessReaders::Every) | None => {}
        }
        predicates
    }

    /// The predicate that the caller reads the `EHR_STATUS` of the EHR
    /// `target`, for a value of it read from the copy on the EHR row: the
    /// gates of its head row ([`Self::on_head`]), probed by the EHR id.
    ///
    /// Where the access evaluator admits every object of an EHR or none,
    /// which [`Self::on_ehr_id`] states, the restriction of processing on the
    /// object alone is left to judge (`unrestricted_status!`). A caller whose
    /// scopes do not cover every template reads no `EHR_STATUS`.
    pub(super) fn on_ehr_status_of(self, target: &Expr) -> Expr {
        if self.withholds_bare_ehrs() {
            return Expr::val(false);
        }
        if !self.access.is_some_and(super::by_object::judges_objects) {
            return Expr::cust_with_exprs(unrestricted_status!("$1"), [target.clone()]);
        }
        let mut probe = sea_query::Query::select();
        probe
            .expr(Expr::val(1))
            .from_as(VoHead::Table, super::expr::iden(STATUS))
            .and_where(col(STATUS, VoHead::EhrId).eq(target.clone()))
            .and_where(col(STATUS, VoHead::Kind).eq(super::literal::own("EHR_STATUS")))
            .and_where(col(STATUS, VoHead::RestrictedAt).is_null());
        for predicate in self.on_head(STATUS, &Read::Latest) {
            probe.and_where(predicate);
        }
        Expr::exists(probe)
    }

    /// Whether the request reads some objects of the EHR `target` and not others;
    /// `None` when it does so of no EHR.
    pub(super) fn judged_by_object(self, target: &Expr) -> Option<Expr> {
        let narrowed = self.caseload.is_some_and(|c| c.within.is_some());
        if self.person_withheld || narrowed {
            return Some(Expr::val(true));
        }
        let by_verdict = self
            .access
            .and_then(|access| super::by_object::judged_by_object(access, target));
        let own = self
            .own_records
            .map(|own| Expr::exists(own_record(own, target.clone())));
        by_verdict.into_iter().chain(own).reduce(Expr::or)
    }

    /// The access evaluator's condition on the EHR id `target` of a
    /// versioned-object root or an EHR source: an EHR none of whose data the
    /// caller may read contributes no row.
    pub(super) fn on_ehr_id(self, target: &Expr) -> Option<Expr> {
        let access = self
            .access
            .and_then(|access| super::access::on_ehr_id(access, target));
        let caseload = self
            .caseload
            .map(|caseload| super::caseload::in_caseload(&caseload.reach, target.clone()));
        match (access, caseload) {
            (Some(access), Some(caseload)) => Some(access.and(caseload)),
            (access, caseload) => access.or(caseload),
        }
    }
}

/// Whether no version of the container `$1` names the `under_care_of` code
/// in its stored text, the canonical rendering, which escapes no ASCII.
const NEVER_CARE: &str = "NOT EXISTS (SELECT FROM version care_v WHERE care_v.vo_id = $1 \
                          AND strpos(care_v.body, '\"under_care_of\"') > 0)";

/// The care gate on the head row `h`: an object of another kind passes, and
/// a `PARTY_RELATIONSHIP` as `care` decides. A version that names the code
/// outside a care relationship is left out as one, never served.
fn care_readable(care: &CareRelationships, h: &str) -> Expr {
    let other = col(h, VoHead::Kind).ne(super::literal::own("PARTY_RELATIONSHIP"));
    let vo = col(h, VoHead::VoId);
    let never = || Expr::cust_with_exprs(NEVER_CARE, [vo.clone()]);
    let refused = |refused: &[uuid::Uuid]| {
        Expr::cust_with_exprs(
            "$1 = ANY(CAST($2 AS uuid[]))",
            [vo.clone(), Expr::val(refused.to_vec())],
        )
    };
    let served = match care {
        CareRelationships::Hidden => never(),
        CareRelationships::Open { refused: none } => refused(none).not(),
        // NOTE: draft access control, ITS-REST Resources, Care Relationships, the head's care
        // fact names the subject and the provider the request may read, in the party store.
        CareRelationships::Bounded {
            persons,
            providers,
            refused: none,
        } => refused(none).not().and(
            never().or(Expr::cust_with_exprs(
                "EXISTS (SELECT FROM binding_caller_fact care_f WHERE care_f.holder_id = $1 \
             AND care_f.kind = 'under_care_of' AND (care_f.party_id = ANY(CAST($2 AS uuid[])) \
             OR (care_f.provider_issuer, care_f.provider_id) IN \
             (SELECT * FROM unnest(CAST($3 AS text[]), CAST($4 AS text[])))))",
                [
                    vo.clone(),
                    Expr::val(persons.to_vec()),
                    Expr::val(
                        providers
                            .iter()
                            .map(|(issuer, _)| issuer.clone())
                            .collect::<Vec<_>>(),
                    ),
                    Expr::val(
                        providers
                            .iter()
                            .map(|(_, id)| id.clone())
                            .collect::<Vec<_>>(),
                    ),
                ],
            )),
        ),
    };
    other.or(served)
}

/// The alias of the head row an `EHR_STATUS` probe reads.
const STATUS: &str = "access_status";

/// The alias of the `ehr` row an own-record probe reads.
const OWN: &str = "own_record_ehr";

/// The probe that finds the EHR `target` among the caller's own records `own`, by its `EHR_STATUS` subject reference.
fn own_record(own: &OwnRecords, target: Expr) -> sea_query::SelectStatement {
    let mut probe = sea_query::Query::select();
    probe
        .expr(Expr::val(1))
        .from_as(Ehr::Table, super::expr::iden(OWN))
        .and_where(col(OWN, Ehr::Id).eq(target))
        .and_where(
            Expr::tuple([col(OWN, Ehr::SubjectId), col(OWN, Ehr::SubjectNamespace)]).in_tuples(
                own.subjects.iter().map(|(id, namespace)| {
                    sea_query::ValueTuple::Two(id.clone().into(), namespace.clone().into())
                }),
            ),
        );
    probe
}
