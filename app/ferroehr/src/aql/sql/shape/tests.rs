// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A statement bound from a shape is the statement the request's own build
//! renders, byte for byte and value for value.

use std::sync::Arc;

use openehr_rm::draft::access_control::terminology::Refusal;
use uuid::Uuid;

use super::Shapes;
use crate::access_eval::care_tie::{CareNeed, Tie};
use crate::access_eval::class::Keepers;
use crate::access_eval::condition::care::{Care, CaredEhr, CaredSubject, ProjectedCare};
use crate::access_eval::condition::pinned::PinnedEhr;
use crate::access_eval::condition::{AccessCondition, CallerKeys, ConditionGroups, VerdictPair};
use crate::access_eval::procedure::{Outcome, Rule, Verdict};
use crate::access_eval::scope::{DataMatch, EhrFact, Polarity, Pred};
use crate::aql::ir::{ParamValue, Params, QueryIr};
use crate::aql::lineage::ArchetypeLineage;
use crate::aql::sql::readers::{EhrAccessReaders, PolicyParties};
use crate::aql::sql::{EhrScopeKind, PreparedQuery, SqlCtx};
use crate::ids::EhrId;
use crate::storage::access_projection::{EhrSubject, Revision};
use openehr_rm::draft::access_control::terminology::care::CarePath;

/// A single-EHR query whose EHR is a parameter.
const PINNED: &str = "SELECT c/uid/value, c/name/value FROM EHR e CONTAINS COMPOSITION c \
                      WHERE e/ehr_id/value = $ehr ORDER BY c/name/value DESC";
/// A population query.
const POPULATION: &str = "SELECT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c";

fn plan(aql: &str) -> QueryIr {
    let ast = openehr_query::parser::parse_str(aql).expect("the query parses");
    crate::aql::lower_query(&ast, crate::config::profile::SpecProfile::default())
        .expect("the query lowers")
}

fn ctx(ehr_access: AccessCondition, lineage: &Arc<ArchetypeLineage>) -> SqlCtx {
    SqlCtx {
        ehr_ids: Vec::new(),
        ehr_scope_kind: EhrScopeKind::Named,
        ehr_access,
        limit: None,
        offset: None,
        archetype_lineage: Arc::clone(lineage),
        policy_parties: PolicyParties::Served,
        access_settings: EhrAccessReaders::Every,
        own_records: None,
        caseload: None,
        care_relationships: crate::aql::sql::readers::CareRelationships::default(),
        composition_reads: crate::aql::sql::composition_reads::CompositionReads::Every,
    }
}

fn ehr_param(ehr: Uuid) -> Params {
    Params::default().with("ehr", ParamValue::Str(ehr.to_string()))
}

/// The objects of one template, the data scope the verdicts read.
fn lab_results() -> Pred {
    Pred::Data(
        Arc::new(DataMatch {
            templates: Some(vec!["lab results".to_owned()]),
            ..DataMatch::default()
        }),
        Polarity::Deny,
    )
}

/// The verdict of an EHR pinned to `ehr`, judged on revision `ordinal`.
fn pinned(ehr: Uuid, ordinal: i32, admitted: Pred) -> AccessCondition {
    AccessCondition::of_parts(
        None,
        Some(Arc::new(PinnedEhr {
            ehr,
            admitted,
            settled: true,
            revision: Revision {
                settings: Some(ordinal),
                subject: Some(EhrSubject::new("local", ehr.to_string())),
            },
        })),
    )
}

/// A verdict that refuses `when` and admits the rest.
fn refusing(when: Pred) -> Verdict {
    Verdict {
        rules: vec![Rule {
            when,
            then: Outcome::Refused(Refusal::PurposeMissing),
            by: Vec::new(),
        }],
        ..Verdict::admit()
    }
}

/// A class condition that reads the caller's moment and parties, with
/// `cared` as its care and `confined` as the EHRs a subject caller reaches.
fn classes(
    now: jiff::Timestamp,
    parties: &[&str],
    cared: Care,
    confined: Option<Vec<Uuid>>,
) -> AccessCondition {
    let facts = Pred::Any(vec![
        Pred::Ehr(EhrFact::Party(2)),
        Pred::Ehr(EhrFact::Within {
            from: Some((0, true)),
            until: Some((1, false)),
        }),
    ]);
    let pair = VerdictPair {
        cared: Verdict::admit(),
        uncared: refusing(Pred::All(vec![lab_results(), facts])),
    };
    AccessCondition::from(ConditionGroups {
        groups: vec![(vec![1, 2], Arc::new(pair))],
        closed: Arc::new(VerdictPair {
            cared: refusing(Pred::True),
            uncared: refusing(Pred::True),
        }),
        default: Some(Arc::new(VerdictPair {
            cared: Verdict::admit(),
            uncared: refusing(lab_results()),
        })),
        cared,
        subject_namespace: "local".into(),
        facts: CallerKeys {
            now,
            parties: parties
                .iter()
                .map(|p| (*p).to_owned())
                .collect::<Vec<_>>()
                .into(),
            keeper: None,
        },
        confined: confined.map(Into::into),
        conflicts: Arc::from([]),
        episodic: false,
    })
}

fn projected(teams: Vec<Uuid>, day: jiff::civil::Date) -> Care {
    Care::Projected(ProjectedCare {
        direct: teams.iter().take(1).copied().collect(),
        principals: teams.into(),
        provider_issuers: vec!["urn:example:providers".to_owned()].into(),
        provider_ids: vec!["hospital".to_owned()].into(),
        day,
        grace: "P14D".to_owned(),
        self_declared: false,
    })
}

/// Prepares the request through `shapes` and holds it to the request's own
/// build.
fn prepared(shapes: &Shapes, ir: &QueryIr, params: &Params, ctx: &SqlCtx) -> PreparedQuery {
    let bound = shapes
        .prepare(ir, params, ctx)
        .expect("the request prepares");
    let built = crate::aql::sql::build_executed(ir, params, ctx).expect("the request builds");
    assert_eq!(bound.sql, built.sql, "the text of the request's own build");
    assert!(
        built.sql.starts_with(crate::aql::exec::READ_MARK),
        "an AQL statement opens with the read mark the fence wait passes over"
    );
    assert_eq!(
        bound.values.0.0, built.values.0.0,
        "the values of the request's own build"
    );
    bound
}

#[test]
fn a_pinned_query_binds_every_ehr_from_one_shape() {
    let ir = plan(PINNED);
    let shapes = Shapes::new(&ir);
    assert_eq!(shapes.live_params, vec!["ehr".to_owned()]);
    let lineage = Arc::new(ArchetypeLineage::default());
    for (round, ehr) in (0..6).map(|_| Uuid::now_v7()).enumerate() {
        let ordinal = i32::try_from(round).expect("a small round");
        let ctx = ctx(pinned(ehr, ordinal, lab_results()), &lineage);
        prepared(&shapes, &ir, &ehr_param(ehr), &ctx);
    }
    assert_eq!(
        shapes.bound(),
        4,
        "the third request on binds from the shape"
    );
}

#[test]
fn an_id_in_any_case_binds_its_canonical_form() {
    let ir = plan(PINNED);
    let shapes = Shapes::new(&ir);
    let lineage = Arc::new(ArchetypeLineage::default());
    for ehr in (0..4).map(|_| Uuid::now_v7()) {
        let params = Params::default().with("ehr", ParamValue::Str(ehr.to_string().to_uppercase()));
        prepared(
            &shapes,
            &ir,
            &params,
            &ctx(pinned(ehr, 1, Pred::True), &lineage),
        );
    }
    assert_eq!(shapes.bound(), 2);
}

#[test]
fn another_verdict_is_another_shape() {
    let ir = plan(PINNED);
    let shapes = Shapes::new(&ir);
    let lineage = Arc::new(ArchetypeLineage::default());
    for admitted in [lab_results(), Pred::True, lab_results(), Pred::True] {
        let ehr = Uuid::now_v7();
        prepared(
            &shapes,
            &ir,
            &ehr_param(ehr),
            &ctx(pinned(ehr, 1, admitted), &lineage),
        );
    }
    assert_eq!(
        shapes.bound(),
        0,
        "each verdict is seen twice and derived once"
    );
    let ehr = Uuid::now_v7();
    prepared(
        &shapes,
        &ir,
        &ehr_param(ehr),
        &ctx(pinned(ehr, 1, Pred::True), &lineage),
    );
    assert_eq!(shapes.bound(), 1);
}

#[test]
fn a_value_that_is_no_id_keys_by_value() {
    let ir = plan(PINNED);
    let shapes = Shapes::new(&ir);
    let lineage = Arc::new(ArchetypeLineage::default());
    let params = Params::default().with("ehr", ParamValue::Str("no id".to_owned()));
    let ctx = ctx(AccessCondition::default(), &lineage);
    for _ in 0..3 {
        prepared(&shapes, &ir, &params, &ctx);
    }
    assert_eq!(shapes.bound(), 1);
    let other = Params::default().with("ehr", ParamValue::Str("no id either".to_owned()));
    prepared(&shapes, &ir, &other, &ctx);
    assert_eq!(shapes.bound(), 1, "another value is another key");
}

#[test]
fn a_parameter_read_as_a_name_keys_by_value() {
    let ir = plan(
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
         WHERE e/ehr_id/value = $ehr AND c/name/value = $ehr",
    );
    let shapes = Shapes::new(&ir);
    assert!(
        shapes.live_params.is_empty(),
        "the parameter is no EHR id alone"
    );
    let lineage = Arc::new(ArchetypeLineage::default());
    for ehr in (0..4).map(|_| Uuid::now_v7()) {
        prepared(
            &shapes,
            &ir,
            &ehr_param(ehr),
            &ctx(AccessCondition::default(), &lineage),
        );
    }
    assert_eq!(shapes.bound(), 0, "every value is a key of its own");
}

#[test]
fn a_class_condition_binds_the_caller_values() {
    let ir = plan(POPULATION);
    let shapes = Shapes::new(&ir);
    let lineage = Arc::new(ArchetypeLineage::default());
    let days = [
        "2026-11-14",
        "2026-11-15",
        "2026-11-16",
        "2026-11-17",
        "2026-11-18",
    ];
    for (round, day) in days.iter().enumerate() {
        let day: jiff::civil::Date = day.parse().expect("a day");
        let now = jiff::Timestamp::now();
        let teams = (0..=round).map(|_| Uuid::now_v7()).collect();
        let parties = ["party-a", "party-b", "party-c"];
        let parties = parties.get(..=round.min(2)).expect("a prefix");
        let mut ctx = ctx(classes(now, parties, projected(teams, day), None), &lineage);
        ctx.limit = Some(20 + i64::try_from(round).expect("a small round"));
        ctx.offset = Some(10 * i64::try_from(round + 1).expect("a small round"));
        prepared(&shapes, &ir, &Params::default(), &ctx);
    }
    assert_eq!(shapes.bound(), 3);
}

#[test]
fn a_census_confinement_and_scope_bind_from_slots() {
    let ir = plan(POPULATION);
    let shapes = Shapes::new(&ir);
    let lineage = Arc::new(ArchetypeLineage::default());
    for round in 1..=4 {
        let subjects: Vec<EhrSubject> = (0..round)
            .map(|_| EhrSubject::new("local", Uuid::now_v7().to_string()))
            .collect();
        let confined = (0..round).map(|_| Uuid::now_v7()).collect();
        let condition = classes(
            jiff::Timestamp::now(),
            &["party"],
            Care::Census(subjects.into_iter().map(uncared_subject).collect()),
            Some(confined),
        );
        let mut ctx = ctx(condition, &lineage);
        ctx.ehr_ids = (0..round).map(|_| EhrId(Uuid::now_v7())).collect();
        ctx.ehr_scope_kind = EhrScopeKind::PopulationSubset;
        prepared(&shapes, &ir, &Params::default(), &ctx);
    }
    assert_eq!(shapes.bound(), 2);
}

#[test]
fn a_pinned_care_read_binds_from_a_slot() {
    let ir = plan(POPULATION);
    let shapes = Shapes::new(&ir);
    let lineage = Arc::new(ArchetypeLineage::default());
    for round in 0..4 {
        let ehrs: Vec<Uuid> = (0..round).map(|_| Uuid::now_v7()).collect();
        let condition = classes(
            jiff::Timestamp::now(),
            &["party"],
            Care::Ehrs(
                ehrs.into_iter()
                    .map(|ehr| cared_ehr(ehr, Vec::new()))
                    .collect(),
            ),
            None,
        );
        prepared(&shapes, &ir, &Params::default(), &ctx(condition, &lineage));
    }
    assert_eq!(shapes.bound(), 2);
}

/// `subject`, held by no tie.
fn uncared_subject(subject: EhrSubject) -> CaredSubject {
    CaredSubject {
        subject,
        ties: Vec::new().into(),
    }
}

/// The EHR `ehr`, held by `ties`.
fn cared_ehr(ehr: Uuid, ties: Vec<Tie>) -> CaredEhr {
    CaredEhr {
        ehr,
        ties: ties.into(),
    }
}

/// A tie of `path` in the role `code`.
fn tie(path: CarePath, code: &str) -> Tie {
    Tie {
        path,
        role: openehr_rm::draft::access_control::terminology::ForeignCode {
            terminology: "HL7_ParticipationType".to_owned(),
            code: code.to_owned(),
        },
        grant: None,
    }
}

/// A class condition whose verdict with care admits only an EHR whose subject
/// the caller holds directly as `RESP`, its care read as `cared`.
fn needing(cared: Care) -> AccessCondition {
    let need = Pred::Care(Arc::new(CareNeed::new(
        Some(vec![tie(CarePath::Direct, "RESP").role]),
        Some(CarePath::Direct),
    )));
    let pair = VerdictPair {
        cared: refusing(Pred::negate(need)),
        uncared: refusing(Pred::True),
    };
    AccessCondition::from(ConditionGroups {
        groups: vec![(vec![1], Arc::new(pair.clone()))],
        closed: Arc::new(pair.clone()),
        default: Some(Arc::new(pair)),
        cared,
        subject_namespace: "local".into(),
        facts: CallerKeys {
            now: jiff::Timestamp::now(),
            parties: Vec::new().into(),
            keeper: None,
        },
        confined: None,
        conflicts: Arc::from([]),
        episodic: false,
    })
}

/// A rule's care roles and path probe the census, the pinned EHRs' ties and
/// the projection with values each request binds from its own slot (#6075).
#[test]
fn a_care_need_binds_its_care_from_slots_in_every_form() {
    let ir = plan(POPULATION);
    let lineage = Arc::new(ArchetypeLineage::default());
    let forms: [fn(usize) -> Care; 3] = [
        |round| {
            Care::Census(
                (0..=round)
                    .map(|_| CaredSubject {
                        subject: EhrSubject::new("local", Uuid::now_v7().to_string()),
                        ties: vec![tie(CarePath::Direct, "RESP"), tie(CarePath::Team, "PART")]
                            .into(),
                    })
                    .collect(),
            )
        },
        |round| {
            Care::Ehrs(
                (0..=round)
                    .map(|_| cared_ehr(Uuid::now_v7(), vec![tie(CarePath::Direct, "CON")]))
                    .collect(),
            )
        },
        |round| {
            projected(
                (0..=round).map(|_| Uuid::now_v7()).collect(),
                jiff::civil::date(2026, 11, 20),
            )
        },
    ];
    for form in forms {
        let shapes = Shapes::new(&ir);
        for round in 0..4 {
            prepared(
                &shapes,
                &ir,
                &Params::default(),
                &ctx(needing(form(round)), &lineage),
            );
        }
        assert_eq!(
            shapes.bound(),
            2,
            "the third request on binds from the shape"
        );
    }
}

#[test]
fn another_lineage_is_another_key() {
    let ir = plan(PINNED);
    let shapes = Shapes::new(&ir);
    for _ in 0..3 {
        let lineage = Arc::new(ArchetypeLineage::default());
        let ehr = Uuid::now_v7();
        prepared(
            &shapes,
            &ir,
            &ehr_param(ehr),
            &ctx(pinned(ehr, 1, Pred::True), &lineage),
        );
    }
    assert_eq!(shapes.bound(), 0);
}

#[test]
fn keys_seen_once_leave_the_shapes_in_use() {
    let ir = plan(PINNED);
    let shapes = Shapes::new(&ir);
    let lineage = Arc::new(ArchetypeLineage::default());
    let request = |admitted: Pred| {
        let ehr = Uuid::now_v7();
        prepared(
            &shapes,
            &ir,
            &ehr_param(ehr),
            &ctx(pinned(ehr, 1, admitted), &lineage),
        );
    };
    for _ in 0..3 {
        request(lab_results());
    }
    assert_eq!(shapes.bound(), 1);
    for n in 0..2 * super::KEYS_PER_PLAN {
        request(Pred::Data(
            Arc::new(DataMatch {
                templates: Some(vec![format!("template {n}")]),
                ..DataMatch::default()
            }),
            Polarity::Deny,
        ));
    }
    request(lab_results());
    assert_eq!(
        shapes.bound(),
        2,
        "the shape in use outlives the keys seen once"
    );
}

/// Under the same restrictive condition and settings readers, a clinical
/// statement carries the per-EHR gates and a demographic one carries only
/// the policy-party mark, since a party belongs to no EHR (#6087).
#[test]
fn a_demographic_statement_carries_no_per_ehr_gate() {
    let lineage = Arc::new(ArchetypeLineage::default());
    let condition = classes(
        jiff::Timestamp::now(),
        &["party"],
        Care::Ehrs(vec![cared_ehr(Uuid::now_v7(), Vec::new())].into()),
        None,
    );
    let mut ctx = ctx(condition, &lineage);
    ctx.policy_parties = PolicyParties::Hidden;
    ctx.access_settings = EhrAccessReaders::Only(Arc::new(Keepers {
        groups: Vec::new(),
        party: None,
    }));
    let built = |aql: &str| {
        crate::aql::sql::build_executed(&plan(aql), &Params::default(), &ctx)
            .expect("the request builds")
    };
    let clinical = built(POPULATION);
    assert!(
        clinical.sql.contains("\"access_settings\""),
        "a clinical statement reads the settings row: {}",
        clinical.sql
    );
    assert!(
        clinical.sql.contains("'EHR_ACCESS'"),
        "a clinical statement gates the EHR_ACCESS objects"
    );
    assert!(
        !clinical.sql.contains("policy_party_at"),
        "{}",
        clinical.sql
    );
    let demographic = built("SELECT p/uid/value FROM PERSON p");
    assert!(
        !demographic.sql.contains("access_settings"),
        "a demographic statement reads no settings row: {}",
        demographic.sql
    );
    assert!(
        !demographic.sql.contains("EHR_ACCESS")
            && !format!("{:?}", demographic.values.0.0).contains("EHR_ACCESS"),
        "a demographic statement gates no EHR_ACCESS object"
    );
    assert!(
        demographic.sql.contains("\"policy_party_at\" IS NULL"),
        "a demographic statement leaves the policy parties out: {}",
        demographic.sql
    );
}

/// A query of EHR rows alone carries the revisions on the first row it
/// serves (#6320), whose number a paged request binds from the offset's slot.
#[test]
fn a_paged_query_of_ehr_rows_binds_its_first_row_from_the_offset() {
    let ir = plan("SELECT e/ehr_id/value FROM EHR e ORDER BY e/ehr_id/value");
    let shapes = Shapes::new(&ir);
    let lineage = Arc::new(ArchetypeLineage::default());
    for round in 1..=5_i64 {
        let mut ctx = ctx(
            classes(
                jiff::Timestamp::now(),
                &["party"],
                Care::Census(Arc::from([])),
                None,
            ),
            &lineage,
        );
        ctx.offset = Some(20 * round);
        let bound = prepared(&shapes, &ir, &Params::default(), &ctx);
        assert!(
            bound
                .sql
                .contains("row_number() OVER ( ORDER BY \"e0\".\"id\" ASC)"),
            "{}",
            bound.sql
        );
    }
    assert_eq!(
        shapes.bound(),
        3,
        "the third request on binds from the shape"
    );
}

/// A path into the `items` of a `FOLDER` reads them without the references
/// to objects the request may not read, wherever the statement opens them: in
/// a cell, a condition, a sort key and an aggregate, with a limit and without
/// (#8439). A query that reads no folder carries none of it.
#[test]
fn a_folder_is_read_without_the_references_a_verdict_withholds() {
    const FILTER: &str = "FROM vo_head folder_ref_head";
    const OPENED: &str = "jsonb_path_query(";
    const FROM: &str = "FROM EHR e CONTAINS FOLDER f WHERE e/ehr_id/value = $ehr";
    let lineage = Arc::new(ArchetypeLineage::default());
    let ehr = Uuid::now_v7();
    let built = |aql: &str, limit: Option<i64>| {
        let mut ctx = ctx(pinned(ehr, 1, lab_results()), &lineage);
        ctx.limit = limit;
        crate::aql::sql::build_executed(&plan(aql), &ehr_param(ehr), &ctx)
            .expect("the request builds")
            .sql
            .to_string()
    };
    let asked = |select: &str, tail: &str| ["SELECT", select, FROM, tail].join(" ");
    for (select, tail) in [
        ("f/items", ""),
        ("f/items/id/value", ""),
        ("f/name/value, f/items/id/value", ""),
        ("DISTINCT f/items", ""),
        ("DISTINCT f/items/id/value", ""),
        ("COUNT(f/items)", ""),
        ("COUNT(DISTINCT f/items/id/value)", ""),
        ("MAX(f/items/id/value)", ""),
        ("f/items/id/value", "ORDER BY f/items/id/value"),
        ("f/items/id/value", "AND f/items/type = 'x'"),
        ("e/ehr_id/value", "AND f/items/id/value = 'x'"),
        ("e/ehr_id/value", "AND NOT f/items/id/value = 'x'"),
        ("e/ehr_id/value", "AND EXISTS f/items[id/value = 'x']"),
        ("e/ehr_id/value", "AND NOT EXISTS f/items[id/value = 'x']"),
        ("f/items[id/value = 'x']/type", ""),
        ("COUNT(f/name/value)", "AND f/items/id/value = 'x'"),
    ] {
        for limit in [None, Some(5)] {
            let sql = built(&asked(select, tail), limit);
            let filters: Vec<usize> = sql
                .split(OPENED)
                .map(|part| part.matches(FILTER).count())
                .collect();
            let [outside, opened @ ..] = filters.as_slice() else {
                panic!("a statement: {sql}");
            };
            assert_eq!(*outside, 0, "{select} {tail} filters where it opens: {sql}");
            assert!(!opened.is_empty(), "{select} {tail} opens the list: {sql}");
            assert!(
                opened.iter().all(|filters| *filters == 1),
                "{select} {tail} opens each list behind one filter: {sql}"
            );
        }
    }
    let sorted = built(&asked("f/name/value", "ORDER BY f/items/id/value"), None);
    assert!(sorted.contains(FILTER), "a sort key alone: {sorted}");
    let named = built(&asked("f/name/value", ""), None);
    assert!(!named.contains(FILTER), "no list is read: {named}");
    assert!(
        !named.contains("AS \"g0_0\""),
        "a name hands no row to the executor: {named}"
    );
    let described = built(&asked("f/archetype_details/rm_version", ""), None);
    assert!(!described.contains(FILTER), "no list is read: {described}");
    assert!(
        described.contains("AS \"g0_0\"") && described.contains("- 'items'"),
        "the row handed to the executor holds no reference: {described}"
    );
    let other = built(PINNED, None);
    assert!(!other.contains(FILTER), "no folder is read: {other}");
}

/// A page that walks the start times states its size and has a shape per size; a size
/// no application pages by, and a page behind an offset, bind theirs and share one
/// shape, so what a client sends decides no more statements.
#[test]
fn a_newest_page_states_the_sizes_applications_page_by() {
    let ir = plan(
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
         ORDER BY c/context/start_time/value DESC",
    );
    let lineage = Arc::new(ArchetypeLineage::default());
    let texts = |pages: &[(i64, Option<i64>)]| {
        let shapes = Shapes::new(&ir);
        let mut texts = std::collections::BTreeSet::new();
        for page in pages {
            let mut ctx = ctx(AccessCondition::default(), &lineage);
            (ctx.limit, ctx.offset) = (Some(page.0), page.1);
            for _ in 0..3 {
                texts.insert(prepared(&shapes, &ir, &Params::default(), &ctx).sql);
            }
        }
        (texts, shapes.bound())
    };
    let (sized, bound) = texts(&[(10, None), (50, None)]);
    assert_eq!((sized.len(), bound), (2, 2), "a statement per size");
    for size in ["LIMIT 10)", "LIMIT 50)"] {
        assert!(sized.iter().any(|sql| sql.contains(size)), "{sized:?}");
    }
    let (other, bound) = texts(&[(17, None), (18, None), (0, None)]);
    assert_eq!((other.len(), bound), (1, 7), "one statement for the others");
    let (late, bound) = texts(&[(10, Some(10)), (10, Some(20)), (50, Some(50))]);
    assert_eq!(
        (late.len(), bound),
        (1, 7),
        "one statement behind an offset"
    );
}

/// A search over the population states what the query names: the template as the
/// store holds it, and a page size once nothing else is bound. A value of a record
/// stays bound (#8870).
#[test]
fn a_population_search_states_only_what_the_query_names() {
    let held = [r"it's \ $1".to_owned(), "lab results".to_owned()].into();
    let lineage = Arc::new(ArchetypeLineage::default().with_templates(held));
    let text = |aql: &str, template: &str, limit: i64| {
        let ir = plan(aql);
        let params = Params::default()
            .with("template", ParamValue::Str(template.to_owned()))
            .with("name", ParamValue::Str("Jansen".to_owned()));
        let mut ctx = ctx(AccessCondition::default(), &lineage);
        ctx.limit = Some(limit);
        let shapes = Shapes::new(&ir);
        for _ in 0..2 {
            prepared(&shapes, &ir, &params, &ctx);
        }
        let bound = prepared(&shapes, &ir, &params, &ctx);
        assert!(bound.shaped, "{aql} runs by name");
        bound.sql.to_string()
    };
    let by = "SELECT c FROM EHR e CONTAINS COMPOSITION c \
              WHERE c/archetype_details/template_id/value = $template";
    let lab = text(by, "lab results", 100);
    assert!(
        lab.contains("= 'lab results'") && lab.contains("LIMIT 100"),
        "{lab}"
    );
    let odd = text(by, r"it's \ $1", 100);
    assert!(odd.contains(r"= E'it\'s \\ $1'"), "{odd}");
    let unknown = text(by, "Jansen", 100);
    assert!(
        !unknown.contains("Jansen") && !unknown.contains("LIMIT 100"),
        "{unknown}"
    );
    let other = text(by, "lab results", 37);
    assert!(!other.contains("LIMIT 37"), "{other}");
    let named = text(
        &format!("{by} AND c/name/value = $name"),
        "lab results",
        100,
    );
    assert!(named.contains("'lab results'"), "{named}");
    assert!(
        !named.contains("Jansen") && !named.contains("LIMIT 100"),
        "{named}"
    );
    let archetype = text(
        "SELECT c FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1]",
        "",
        50,
    );
    assert!(
        archetype.contains("'encounter'") && !archetype.contains("LIMIT 50"),
        "{archetype}"
    );
    let inside = text(
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.lab.v1]",
        "",
        50,
    );
    assert!(
        inside.contains("'lab'") && inside.contains("LIMIT 50"),
        "{inside}"
    );
    let uids = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c";
    let listed = text(uids, "", 50);
    assert!(listed.contains("LIMIT 50"), "{listed}");
    let ordered = text(
        &format!(
            "{uids} WHERE c/archetype_details/template_id/value = $template \
             ORDER BY c/context/start_time/value DESC"
        ),
        "lab results",
        50,
    );
    assert!(
        !ordered.contains("lab results")
            && !ordered.contains("LIMIT 50")
            && ordered.contains(r#""kind" IN ($"#)
            && ordered.contains(r#""is_queryable" = $"#),
        "{ordered}"
    );
    let by_value = text(
        &format!("{uids} CONTAINS ELEMENT el WHERE el/value/value = $name"),
        "",
        50,
    );
    assert!(
        !by_value.contains("LIMIT 50") && !by_value.contains("<> '523'"),
        "{by_value}"
    );
}

/// Of the texts that name a template a bounded number runs by name, and a text
/// already admitted stays so (#8870).
#[test]
fn a_bounded_number_of_template_texts_runs_by_name() {
    let id = |n: usize| format!("template {n}");
    let lineage = Arc::new(ArchetypeLineage::default().with_templates((0..400).map(id).collect()));
    let ir = plan(
        "SELECT c FROM EHR e CONTAINS COMPOSITION c \
         WHERE c/archetype_details/template_id/value = $template",
    );
    let shapes = Shapes::new(&ir);
    let runs_by_name = |n: usize| {
        let params = Params::default().with("template", ParamValue::Str(id(n)));
        let ctx = ctx(AccessCondition::default(), &lineage);
        for _ in 0..2 {
            prepared(&shapes, &ir, &params, &ctx);
        }
        prepared(&shapes, &ir, &params, &ctx).shaped
    };
    let most = crate::aql::lineage::stated::MOST;
    assert_eq!((0..400).filter(|n| runs_by_name(*n)).count(), most);
    assert!(runs_by_name(0), "the first text keeps its place");
    assert!(!runs_by_name(399), "a late one finds none");
}
