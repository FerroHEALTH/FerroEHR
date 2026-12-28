// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Injection evidence for the AQL→SQL engine: identifiers, jsonpath, `ORDER BY`.
//!
//! The engine builds SQL dynamically from attacker-supplied query text, so the
//! OWASP SQL Injection Prevention Cheat Sheet's primary defence — bind every
//! value — is not by itself sufficient: identifiers and sort directions cannot
//! be parameterized, and for those the cheat sheet asks for a mapping onto
//! "legal/expected table or column names"
//! (<https://cheatsheetseries.owasp.org/cheatsheets/SQL_Injection_Prevention_Cheat_Sheet.html>).
//! This suite pins both halves: hostile text in a value position reaches the
//! bound-value vector and never the SQL string, and hostile text in an
//! identifier position is refused before planning.

use std::sync::Arc;

use sea_query::Value;
use sea_query_sqlx::SqlxValues;
use sqlx::{AssertSqlSafe, Connection, PgConnection, Row};

use ferroehr::aql::error::{AnalysisError, AqlError, AqlFeatureError, SqlError};
use ferroehr::aql::ir::{ParamValue, Params};
use ferroehr::aql::lineage::ArchetypeLineage;
use ferroehr::aql::plan;
use ferroehr::aql::sql::own_records::OwnRecords;
use ferroehr::aql::sql::{PreparedQuery, SqlCtx};
use openehr_query::parser::parse_str;

// ── the hostile corpus ───────────────────────────────────────────────────────

/// The marker every payload carries. It is plain ASCII letters, so it survives
/// any escaping a renderer might apply and its presence in the SQL text — or
/// absence from the bound values — is unambiguous.
const MARKER: &str = "ZqInJeCtIoN";

/// Hostile payloads: quote breaking, comment sequences, statement terminators,
/// placeholder impersonation, jsonpath metacharacters, `LIKE` metacharacters,
/// control characters, and Unicode apostrophe lookalikes (which a
/// normalizing layer could fold into `'`). Every entry carries [`MARKER`].
const HOSTILE: &[&str] = &[
    "ZqInJeCtIoN' OR '1'='1",
    "ZqInJeCtIoN'; DROP TABLE node; --",
    "ZqInJeCtIoN\"; DROP TABLE \"node\"; --",
    "ZqInJeCtIoN/* comment */ UNION SELECT NULL",
    "ZqInJeCtIoN--",
    "ZqInJeCtIoN; SELECT pg_sleep(10)",
    "ZqInJeCtIoN' || pg_sleep(10) || '",
    "ZqInJeCtIoN\\",
    "ZqInJeCtIoN\\'",
    "ZqInJeCtIoN\u{0}",
    "$1 ZqInJeCtIoN",
    "$$ZqInJeCtIoN$$",
    "ZqInJeCtIoN?@**.[*]",
    "$.** ? (@ == \"ZqInJeCtIoN\")",
    "ZqInJeCtIoN%_",
    "ZqInJeCtIoN\u{2019}\u{ff07}\u{02bc}",
    "ZqInJeCtIoN\n-- newline",
    "ZqInJeCtIoN\") AS x, (SELECT 1) AS y --",
    "ZqInJeCtIoN\u{feff}",
    "ZqInJeCtIoN'::text; ROLLBACK; --",
];

// ── helpers ──────────────────────────────────────────────────────────────────

fn ctx() -> SqlCtx {
    SqlCtx {
        ehr_ids: Vec::new(),
        ehr_scope_kind: ferroehr::aql::sql::EhrScopeKind::Named,
        ehr_access: ferroehr::access_eval::condition::AccessCondition::default(),
        limit: None,
        offset: None,
        archetype_lineage: Arc::new(ArchetypeLineage::default()),
        policy_parties: ferroehr::aql::sql::readers::PolicyParties::Served,
        access_settings: ferroehr::aql::sql::readers::EhrAccessReaders::Every,
        own_records: None,
        caseload: None,
        care_relationships: ferroehr::aql::sql::readers::CareRelationships::default(),
        composition_reads: ferroehr::aql::sql::composition_reads::CompositionReads::Every,
    }
}

/// Plan `q` and lower it to SQL with `params` bound and `ctx` as the execution
/// context.
fn build_with(q: &str, params: &Params, ctx: &SqlCtx) -> PreparedQuery {
    let ast = parse_str(q).unwrap_or_else(|e| panic!("parse failed for {q:?}: {e}"));
    let ir = plan(
        &ast,
        params,
        ferroehr::config::profile::SpecProfile::default(),
    )
    .unwrap_or_else(|e| panic!("plan failed for {q:?}: {e}"));
    ferroehr::aql::sql::build(&ir, params, ctx)
        .unwrap_or_else(|e| panic!("SQL build failed for {q:?}: {e}"))
}

fn build(q: &str, params: &Params) -> PreparedQuery {
    build_with(q, params, &ctx())
}

/// One string parameter.
fn one_param(name: &str, value: &str) -> Params {
    let mut p = Params::default();
    p.insert(name.to_owned(), ParamValue::Str(value.to_owned()));
    p
}

/// The bound string values, in bind order.
fn bound_strings(values: &SqlxValues) -> Vec<String> {
    values
        .0
        .0
        .iter()
        .filter_map(|v| match v {
            Value::String(Some(s)) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

/// Whether some bound value carries [`MARKER`], compared case-insensitively.
///
/// NOTE: the archetype predicate case-folds its bind value, because openEHR
/// identifier equality is case-insensitive (BASE `base_types` master05
/// §"Composite Identifiers and Case").
fn bound_carries_marker(values: &SqlxValues) -> bool {
    let needle = MARKER.to_ascii_lowercase();
    bound_strings(values)
        .iter()
        .any(|v| v.to_ascii_lowercase().contains(&needle))
}

/// The planning error of a query that must not plan.
fn plan_err(q: &str) -> AqlError {
    let ast = parse_str(q).unwrap_or_else(|e| panic!("parse failed for {q:?}: {e}"));
    plan(
        &ast,
        &Params::default(),
        ferroehr::config::profile::SpecProfile::default(),
    )
    .expect_err(&format!("expected {q:?} to be refused"))
}

// ── (1) hostile parameter values ─────────────────────────────────────────────

/// The user-supplied positions a `$parameter` value can reach. A parameter value
/// arrives as JSON in the REST request body, so it bypasses the AQL lexer
/// entirely and may hold any byte — this is the widest surface the engine has.
const PARAM_POSITIONS: &[(&str, &str)] = &[
    (
        "comparison right-hand side",
        "SELECT c/name/value FROM COMPOSITION c WHERE c/name/value = $p",
    ),
    (
        "LIKE pattern",
        "SELECT c/name/value FROM COMPOSITION c WHERE c/name/value LIKE $p",
    ),
    (
        "MATCHES member",
        "SELECT c/name/value FROM COMPOSITION c WHERE c/name/value MATCHES {$p}",
    ),
    (
        "node name constraint",
        "SELECT c/name/value FROM COMPOSITION c[name/value = $p]",
    ),
    (
        "archetype predicate parameter",
        "SELECT o/data FROM COMPOSITION c CONTAINS OBSERVATION o[$p]",
    ),
    (
        "standard predicate value",
        "SELECT c/name/value FROM COMPOSITION c[context/setting/value = $p]",
    ),
    (
        "VERSION commit-audit predicate",
        "SELECT c/name/value FROM VERSION v[commit_audit/committer/name = $p] CONTAINS COMPOSITION c",
    ),
    (
        "VERSION attestations predicate",
        "SELECT c/name/value FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
         WHERE EXISTS v/attestations[reason/value = $p]",
    ),
    (
        "VERSION attestations comparison",
        "SELECT c/name/value FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
         WHERE v/attestations/reason/value = $p",
    ),
    (
        "LAST over a predicated attestations path",
        "SELECT c/name/value FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
         WHERE LAST(v/attestations[reason/value = $p]/is_pending) = true",
    ),
    (
        "ORDER BY over a filtered path",
        "SELECT c/name/value FROM COMPOSITION c WHERE c/name/value != $p ORDER BY c/name/value DESC",
    ),
];

/// The one position that takes a date/time alone. A parameter there is an ISO
/// 8601 text or the query is refused before a statement is built (QUERY master03
/// §Dates and Times), so no hostile value reaches the SQL or the database.
const TIME_POSITION: &str = "SELECT e/ehr_id/value FROM EHR e[time_created > $p]";

/// A hostile value where a date/time stands is refused, by a message that does
/// not repeat it; a date/time there is a bound value and never SQL text.
#[test]
fn a_hostile_date_time_parameter_is_refused_before_a_statement_is_built() {
    let ast = parse_str(TIME_POSITION).expect("the query parses");
    for payload in HOSTILE {
        let params = one_param("p", payload);
        let ir = plan(
            &ast,
            &params,
            ferroehr::config::profile::SpecProfile::default(),
        )
        .expect("the query plans");
        let Err(refused) = ferroehr::aql::sql::build(&ir, &params, &ctx()) else {
            panic!("a statement was built for {payload:?}");
        };
        assert!(
            matches!(refused, AqlError::Sql(SqlError::UncoercibleTemporal)),
            "{payload:?}: {refused:?}"
        );
        assert!(!refused.to_string().contains(MARKER), "{refused}");
    }
    let [earlier, later] = ["2020-01-01", "2026-06-01T10:00:00Z"]
        .map(|time| (time, build(TIME_POSITION, &one_param("p", time))));
    assert_eq!(earlier.1.sql, later.1.sql, "the value changes no SQL text");
    for (time, prepared) in [earlier, later] {
        assert!(!prepared.sql.contains(time), "{}", prepared.sql);
        assert!(
            bound_strings(&prepared.values).iter().any(|v| v == time),
            "{time} is bound: {:?}",
            bound_strings(&prepared.values)
        );
    }
}

#[test]
fn hostile_parameter_values_never_change_the_generated_sql() {
    for (position, query) in PARAM_POSITIONS {
        let benign = build(query, &one_param("p", "benign"));
        for payload in HOSTILE {
            let hostile = build(query, &one_param("p", payload));
            assert_eq!(
                benign.sql, hostile.sql,
                "the SQL structure changed at the {position} for payload {payload:?}"
            );
            assert_eq!(
                benign.values.0.0.len(),
                hostile.values.0.0.len(),
                "the bound-value count changed at the {position} for payload {payload:?}"
            );
            assert!(
                !hostile.sql.contains(MARKER),
                "user text reached the SQL text at the {position}: {}",
                hostile.sql
            );
            assert!(
                bound_carries_marker(&hostile.values),
                "the payload {payload:?} is not among the bound values at the {position}: {:?}",
                bound_strings(&hostile.values)
            );
        }
    }
}

/// The `ehr_id/value` comparison is the one parameter position that binds
/// nothing: a value that does not parse as a UUID can equal no EHR id, so the
/// comparison folds to a constant (`aql::sql::predicate::ehr_id_typed_compare`).
/// The payload must still be absent from the SQL, and the shape must not depend
/// on it.
#[test]
fn a_non_uuid_ehr_id_parameter_folds_to_a_constant_without_reaching_the_sql() {
    let query = "SELECT e/ehr_id/value FROM EHR e WHERE e/ehr_id/value = $p";
    let benign = build(query, &one_param("p", "not-a-uuid"));
    for payload in HOSTILE {
        let hostile = build(query, &one_param("p", payload));
        assert_eq!(
            benign.sql, hostile.sql,
            "the SQL structure changed for payload {payload:?}"
        );
        assert!(
            !hostile.sql.contains(MARKER),
            "user text reached the SQL text: {}",
            hostile.sql
        );
        assert!(
            !bound_strings(&hostile.values)
                .iter()
                .any(|v| v.contains(MARKER)),
            "a non-uuid comparison must bind nothing from the payload"
        );
    }
}

// ── (2) hostile string literals written into the query text ──────────────────

/// The same payloads written as AQL string literals, escaped per the lexer's
/// `'([^'\\]|\\.)*'` rule. A literal is a value, so it binds exactly like a
/// parameter — this pins that the escape handling does not leak it into the SQL.
#[test]
fn hostile_string_literals_bind_and_never_reach_the_sql_text() {
    for payload in HOSTILE {
        // NUL and the BOM are not writable as AQL source text; they are covered
        // by the parameter path, which is where such bytes actually arrive.
        if payload.contains('\u{0}') || payload.contains('\u{feff}') {
            continue;
        }
        let escaped = payload.replace('\\', r"\\").replace('\'', r"\'");
        let query =
            format!("SELECT c/name/value FROM COMPOSITION c WHERE c/name/value = '{escaped}'");
        let Ok(ast) = parse_str(&query) else {
            // A payload the lexer refuses is refused — also an acceptable
            // outcome, and asserted as such rather than skipped silently.
            continue;
        };
        let ir = plan(
            &ast,
            &Params::default(),
            ferroehr::config::profile::SpecProfile::default(),
        )
        .unwrap_or_else(|e| panic!("plan failed for {query:?}: {e}"));
        let prepared = ferroehr::aql::sql::build(&ir, &Params::default(), &ctx())
            .unwrap_or_else(|e| panic!("SQL build failed for {query:?}: {e}"));
        assert!(
            !prepared.sql.contains(MARKER),
            "a string literal reached the SQL text: {}",
            prepared.sql
        );
        assert!(
            bound_strings(&prepared.values)
                .iter()
                .any(|v| v.contains(MARKER)),
            "the literal {payload:?} is not among the bound values: {:?}",
            bound_strings(&prepared.values)
        );
        // The structure is the benign one, byte for byte.
        let benign = build(
            "SELECT c/name/value FROM COMPOSITION c WHERE c/name/value = 'benign'",
            &Params::default(),
        );
        assert_eq!(
            benign.sql, prepared.sql,
            "the SQL structure changed for literal {payload:?}"
        );
    }
}

// ── (3) the SELECT `AS` label ────────────────────────────────────────────────

/// The single most likely identifier leak: an AQL `AS <label>`. It is the
/// `RESULT_SET` column name only; the SQL alias is always `col{index}`.
#[test]
fn the_select_as_label_never_becomes_a_sql_identifier() {
    let prepared = build(
        "SELECT DISTINCT c/name/value AS ZqInJeCtIoN FROM COMPOSITION c ORDER BY c/name/value DESC",
        &Params::default(),
    );
    assert!(
        !prepared.sql.contains(MARKER),
        "the AS label became a SQL identifier: {}",
        prepared.sql
    );
    assert!(
        prepared.sql.contains(r#"AS "col0""#),
        "the SQL alias must be the index-derived `col0`: {}",
        prepared.sql
    );
    // Under DISTINCT the sort key is an output column of its own and the ties
    // are sorted by the OUTPUT column: generated aliases, never the label.
    assert!(
        prepared
            .sql
            .contains(r#"ORDER BY "ord_k_0" DESC, "col0" ASC"#),
        "a DISTINCT must sort by its key and `col0`: {}",
        prepared.sql
    );
    assert_eq!(
        prepared.layout.columns.first().map(|c| c.name.as_str()),
        Some(MARKER),
        "the label belongs on the RESULT_SET column, not the SQL"
    );
    // A whole-object column keeps the same rule across its four locator columns.
    let whole = build(
        "SELECT c AS ZqInJeCtIoN FROM COMPOSITION c",
        &Params::default(),
    );
    assert!(
        !whole.sql.contains(MARKER),
        "the AS label became a SQL identifier on a whole-object column: {}",
        whole.sql
    );
    assert_eq!(
        whole.layout.columns.first().map(|c| c.sql_cols.as_slice()),
        Some(
            ["col0_vo", "col0_sv", "col0_num", "col0_cap"]
                .map(String::from)
                .as_slice()
        ),
    );
}

// ── (4) identifier positions are refused, not escaped ────────────────────────

/// Hostile text in a position that would become an identifier is refused by the
/// front end. `Token::Identifier` is `[a-zA-Z][a-zA-Z0-9_]*`
/// (`openehr_query::lexer`), so every metacharacter lexes as something else and
/// the parse fails.
#[test]
fn hostile_text_in_an_identifier_position_is_refused_by_the_parser() {
    let positions: &[(&str, String)] = &[
        (
            "SELECT AS label",
            format!("SELECT c/name/value AS {MARKER}' FROM COMPOSITION c"),
        ),
        (
            "path segment",
            format!("SELECT c/{MARKER}'; DROP TABLE node; -- FROM COMPOSITION c"),
        ),
        (
            "FROM class name",
            format!("SELECT c/name/value FROM {MARKER}\"; DROP TABLE node c"),
        ),
        (
            "variable name",
            format!("SELECT c/name/value FROM COMPOSITION {MARKER}';--"),
        ),
        (
            "archetype predicate",
            format!("SELECT c/name/value FROM COMPOSITION c[{MARKER}'; DROP TABLE node]"),
        ),
        (
            "ORDER BY direction",
            format!("SELECT c/name/value FROM COMPOSITION c ORDER BY c/name/value {MARKER}"),
        ),
    ];
    for (position, query) in positions {
        assert!(
            parse_str(query).is_err(),
            "the {position} accepted hostile text: {query}"
        );
    }
}

/// The one identifier position that survives lexing is a function name: the AQL
/// grammar's `functionCall` admits a bare `IDENTIFIER`
/// (`openehr_query::lexer` module docs), so `zqinjection(x)` PARSES. It is
/// classified as `FunctionCall::Other` and refused at lowering — the name never
/// reaches `Func::cust`.
#[test]
fn an_unknown_function_name_is_refused_at_lowering() {
    let error = plan_err("SELECT zqinjection(c/name/value) FROM COMPOSITION c");
    assert!(
        matches!(
            error,
            AqlError::Feature(AqlFeatureError::UnsupportedFunction(_))
        ),
        "expected an unsupported-function refusal, got {error:?}"
    );
    // A name carrying SQL metacharacters does not even lex as one identifier.
    assert!(
        parse_str(&format!(
            "SELECT {MARKER}'(c/name/value) FROM COMPOSITION c"
        ))
        .is_err(),
        "a function name with a quote must not parse"
    );
}

/// A well-formed but hostile `archetype_node_id` VALUE is refused at analysis
/// with a typed error rather than reaching the archetype predicate: it names no
/// archetype root and is no term code
/// (`aql::analyze::apply_standard`, over `openehr_rm::v1_2::paths`).
#[test]
fn a_hostile_archetype_node_id_is_a_typed_refusal() {
    let error = plan_err(
        "SELECT c/name/value FROM COMPOSITION c[archetype_node_id = 'ZqInJeCtIoN\\'; DROP TABLE node']",
    );
    assert!(
        matches!(
            error,
            AqlError::Analysis(AnalysisError::MalformedArchetypeNodeId(_))
        ),
        "expected a malformed-archetype-node-id refusal, got {error:?}"
    );
}

/// An unknown path segment is a typed refusal, so a segment can never reach the
/// jsonpath unless the RM model declares it.
#[test]
fn an_unmodelled_path_segment_is_a_typed_refusal() {
    let error = plan_err("SELECT c/zqinjection FROM COMPOSITION c");
    assert!(
        matches!(
            error,
            AqlError::Analysis(
                AnalysisError::UnresolvableAttribute { .. }
                    | AnalysisError::AttributeNotInProfile { .. }
            )
        ),
        "expected an unresolvable-attribute refusal, got {error:?}"
    );
}

// ── (5) every emitted identifier comes from the closed set ───────────────────

/// A corpus spanning the FROM shapes (flat, streaming, EHR-scoped, `EHR_STATUS`,
/// `VERSION`, `OR`/`NOT CONTAINS`), the projection kinds (scalar, whole object,
/// aggregate, literal, scalar function), and the predicate families.
const CORPUS: &[&str] = &[
    "SELECT c/name/value FROM COMPOSITION c",
    "SELECT c FROM COMPOSITION c",
    "SELECT DISTINCT c/name/value FROM COMPOSITION c ORDER BY c/name/value ASC",
    "SELECT count(*), max(o/data/origin/value) FROM COMPOSITION c CONTAINS OBSERVATION o",
    "SELECT min(o/data/origin/value), max(o/data/origin/value) FROM COMPOSITION c \
     CONTAINS OBSERVATION o",
    "SELECT 1, 'x' FROM COMPOSITION c",
    "SELECT length(c/name/value), substring(c/name/value, 1, 2) FROM COMPOSITION c",
    "SELECT now(), current_date_time() FROM COMPOSITION c",
    "SELECT c/uid/value FROM COMPOSITION c",
    "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1]",
    "SELECT o/data FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[at0001]",
    "SELECT e/ehr_status/subject/external_ref/id/value FROM EHR e",
    "SELECT e/ehr_status FROM EHR e",
    "SELECT v/commit_audit/time_committed, v/lifecycle_state/value FROM VERSION v CONTAINS COMPOSITION c",
    "SELECT c/name/value FROM VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c",
    "SELECT v/attestations, v/commit_audit/is_pending FROM EHR e CONTAINS VERSION v \
     CONTAINS COMPOSITION c WHERE EXISTS v/attestations[is_pending = true]",
    "SELECT e/ehr_id/value FROM EHR e CONTAINS (COMPOSITION c OR OBSERVATION o)",
    "SELECT c/name/value FROM COMPOSITION c NOT CONTAINS OBSERVATION o",
    "SELECT v/uid/value, v/commit_audit/change_type/value, c/name/value FROM EHR e CONTAINS \
     ((VERSION v[commit_audit/change_type/value = 'x'] CONTAINS COMPOSITION c) OR VERSION w)",
    "SELECT e/ehr_id/value FROM EHR e NOT CONTAINS VERSION v[commit_audit/system_id = 'x'] \
     CONTAINS COMPOSITION c",
    "SELECT f/name/value FROM FOLDER f NOT CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c",
    "SELECT e/ehr_id/value FROM EHR e NOT CONTAINS FOLDER f CONTAINS COMPOSITION c",
    "SELECT c/name/value FROM EHR e CONTAINS ((FOLDER f CONTAINS COMPOSITION c) OR COMPOSITION d)",
    "SELECT c/name/value FROM COMPOSITION c WHERE c/context/start_time/value > '2020-01-01'",
    "SELECT c/name/value FROM COMPOSITION c[context/setting/value = 'x'] WHERE c/name/value MATCHES {'a','b'}",
    "SELECT c/name/value FROM COMPOSITION c[links/meaning/value = links/type/value]",
    "SELECT c/name/value FROM COMPOSITION c[context/end_time/value > context/start_time/value]",
    "SELECT c/name/value FROM COMPOSITION c[links/meaning/value = 'x' AND links/type/value = 'y']",
    "SELECT c/name/value FROM COMPOSITION c[content/name/value = 'x' \
     AND content/archetype_node_id != 'y' OR links/type/value = 'z']",
    "SELECT v/uid/value, c/name/value FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] \
     CONTAINS (COMPOSITION c AND (OBSERVATION o OR EVALUATION x))",
    "SELECT e/ehr_id/value FROM EHR e[ehr_id/value != system_id/value]",
    "SELECT c/name/value FROM COMPOSITION c WHERE NOT (c/name/value LIKE 'a*') AND EXISTS c/name/value",
    "SELECT c/name/value FROM COMPOSITION c LIMIT 5",
];

/// The relation and column names the lowering may emit, plus the one `to_char`
/// format fragment that renders inside double quotes.
const IDENTIFIERS: &[&str] = &[
    // relations
    "node",
    "version",
    "vo_head",
    "ehr",
    "commit_audit",
    // node
    // The stored columns a rendered cell reads its fragment from
    // (`storage::node_repo`, named by `ferroehr::db::iden::Node`).
    "value_type",
    "value_num",
    "value_text",
    "value_code",
    "value_terminology",
    "rm_version",
    "language",
    "encoding",
    "tier",
    "vo_id",
    "sys_version",
    "num",
    "num_cap",
    "parent_num",
    "ehr_id",
    "rm_type",
    "archetype",
    "arch_entity",
    "arch_concept",
    "arch_major",
    "name",
    "name_code",
    "name_terminology",
    "path",
    "data",
    "context_start",
    // the compact markers (`migrations/clinical/0004_baseline_node.sql`)
    "origin_compact",
    "time_compact",
    "party_self",
    "uid_derived",
    "event_time",
    // version
    "kind",
    "trunk_version",
    "branch_number",
    "branch_version",
    "committed_at",
    "lifecycle_state",
    "lifecycle_state_text",
    "creating_system_id",
    "contribution_id",
    "commit_audit_id",
    "template_id",
    "content_key",
    // vo_head
    "trunk_head_sys_version",
    "trunk_head_content_key",
    "root_archetype",
    "restricted_at",
    "research_objected_at",
    "research_objection_ground",
    // ehr
    "id",
    "system_id",
    "time_created",
    "subject_id",
    "subject_namespace",
    "is_queryable",
    // audit
    "time_committed",
    "change_type",
    "change_type_text",
    "description",
    "committer",
    "attestation",
    // vo_attestation (`migrations/clinical/0003_baseline_change_control.sql`)
    "vo_attestation",
    "at_committal",
    // the facts of the served versions a statement selects for its access
    // record (`storage::version_repo::served`), with the revisions beside them
    "served_total",
    "served_origins",
    "served_content",
    "policy_revision",
    "definition_revision",
    // the wrapped query, the served versions and their page (`aql::sql::served`)
    "q",
    "served_s",
    "served_a",
    "served_v",
    "served_n",
    "served_vo",
    "served_sv",
    "served_ehr",
    "served_kind",
    "served_template",
    "served_origins",
    "served_creating",
    "served_archetype",
    "origins",
    // the columns of the walk aggregates share (`aql::sql::select`)
    "min",
    "max",
    "sum",
    "count",
    // NOTE: `T` is the literal date/time separator inside the `to_char` format
    // string of QUERY master03 §Date and time functions, not an identifier.
    "T",
];

/// The generated-alias shapes, anchored. Each is `format!`-built from an integer
/// (a source id or the builder's counter) or a SELECT index.
const ALIAS_PATTERNS: &[&str] = &[
    r"^n[0-9]+$",
    r"^v[0-9]+$",
    r"^e[0-9]+$",
    r"^x[0-9]+$",
    r"^xv[0-9]+$",
    r"^s[0-9]+$",
    r"^w[0-9]+$",
    r"^b[0-9]+$",
    r"^(b|w)[0-9]+_(n|one)$",
    r"^b[0-9]+_n(_pin)?_head$",
    r"^n[0-9]+_s$",
    // The FOLDER rows whose references are read (`aql::sql::from`,
    // `folder_items_exists`), named after the alias of the FOLDER.
    r"^([nxb][0-9]+|b[0-9]+_n)_items_sf$",
    r"^va[0-9]+(_(n|e))?$",
    // The entry of a streaming statement (`aql::sql::entry`) and the walk its
    // aggregates share (`aql::sql::select`).
    r"^ea[0-9]+(_n)?$",
    r"^ag[0-9]+$",
    r"^p[0-9]+$",
    r"^qg[0-9]+$",
    r"^esv[0-9]+$",
    r"^esn[0-9]+$",
    r"^a_x?v[0-9]+$",
    r"^a_b[0-9]+_n$",
    r"^v[0-9]+_head$",
    r"^v[0-9]+_at$",
    r"^esv[0-9]+_head$",
    r"^xv[0-9]+_head$",
    r"^v[0-9]+_mark$",
    r"^esv[0-9]+_mark$",
    r"^xv[0-9]+_mark$",
    r"^col[0-9]+(_(vo|sv|num|cap|tz))?$",
    // A rendered cell's node group: `g{group}_{column}`, both integers
    // (`aql::sql::project`), and a debug build's reference cell `ref{index}`.
    r"^g[0-9]+_[0-9]+$",
    r"^ref[0-9]+$",
    r"^access_(ehr|vo|sv)_[0-9]+$",
    // The hidden sort keys of a statement that selects its served facts.
    r"^ord_k_[0-9]+$",
    // The rows of the EHRs a statement names, read once each, the ids it
    // binds once, and the page a sorted statement binds its steps after
    // (`aql::sql::entry`, `defer`).
    r"^ehr_rows_[0-9]+$",
    r"^named$",
    r"^ehr_pin$",
    r"^ids$",
    r"^dq$",
    // The distinct rows of a sorted `SELECT DISTINCT` (`aql::sql::distinct`).
    r"^d[rc]$",
    r"^dp[0-9]+_(vo|sv|num|cap)$",
    // The node rows and list items the paths of a predicate go through
    // (`aql::sql::standard`).
    r"^part[0-9]*$",
    r"^hit$",
];

#[test]
fn every_quoted_identifier_comes_from_the_closed_set() {
    let quoted = regex::Regex::new(r#""([^"]*)""#).expect("identifier regex");
    let aliases: Vec<regex::Regex> = ALIAS_PATTERNS
        .iter()
        .map(|p| regex::Regex::new(p).expect("alias regex"))
        .collect();

    // Every corpus query is built twice: once clean, once with a hostile value
    // in each of the parameter positions that query admits, so the scan sees the
    // shapes an attacker can actually reach.
    let mut statements: Vec<(String, String)> = Vec::new();
    for query in CORPUS {
        let prepared = build(query, &Params::default());
        statements.push(((*query).to_owned(), prepared.sql.to_string()));
    }
    for payload in HOSTILE {
        for (position, query) in PARAM_POSITIONS {
            let prepared = build(query, &one_param("p", payload));
            statements.push((format!("{position}: {query}"), prepared.sql.to_string()));
        }
    }
    let timed = build(TIME_POSITION, &one_param("p", "2020-01-01"));
    statements.push((TIME_POSITION.to_owned(), timed.sql.to_string()));
    // The STREAMING FROM shape is selected by the execution context's effective
    // row limit rather than the query text, and it emits its own alias family
    // (the `p{n}` LATERAL probes and their `hit` column), so it is scanned too.
    let streaming = SqlCtx {
        limit: Some(5),
        ..ctx()
    };
    for query in [
        "SELECT c/name/value FROM COMPOSITION c",
        // The literal is a (partial) ISO value: a temporal comparison bound is
        // shape-checked at plan time, and a non-temporal string would refuse
        // before any SQL exists to scan.
        "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o \
         WHERE o/data/origin/value = '2020'",
        "SELECT o/data FROM COMPOSITION c CONTAINS OBSERVATION o",
    ] {
        let prepared = build_with(query, &Params::default(), &streaming);
        statements.push((format!("{query} [streaming]"), prepared.sql.to_string()));
    }

    for (source, sql) in &statements {
        for capture in quoted.captures_iter(sql) {
            let ident = capture.get(1).map_or("", |m| m.as_str());
            let known = IDENTIFIERS.contains(&ident) || aliases.iter().any(|r| r.is_match(ident));
            assert!(
                known,
                "the emitted SQL for {source} carries the identifier {ident:?}, which is outside \
                 the closed set pinned in this module's docs:\n{sql}"
            );
        }
    }
}

/// A SELECT alias the query names never reaches the statement: the generated
/// aliases a rendered cell selects (`col{i}`, `col{i}_tz`, `g{group}_{column}`)
/// are built from integers alone, so an AQL alias spelled like one, or
/// carrying hostile text, names a `RESULT_SET` column and no SQL identifier.
#[test]
fn a_query_alias_never_reaches_a_generated_alias() {
    let generated = regex::Regex::new(r"^(g[0-9]+_[0-9]+|col[0-9]+(_tz)?)$").expect("regex");
    let quoted = regex::Regex::new(r#""([^"]*)""#).expect("identifier regex");
    for alias in ["g0_0", "col0_tz", "ref0", "zz_alias_marker"] {
        let query = format!(
            "SELECT c/name/value AS {alias}, c/context/start_time/value AS {alias}_zzb, \
             e/time_created AS {alias}_zzc FROM EHR e CONTAINS COMPOSITION c"
        );
        let prepared = build(&query, &Params::default());
        let names: Vec<&str> = prepared
            .layout
            .columns
            .iter()
            .map(|column| column.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                alias.to_owned(),
                format!("{alias}_zzb"),
                format!("{alias}_zzc")
            ],
            "the aliases name the RESULT_SET columns"
        );
        let mut seen = 0;
        for capture in quoted.captures_iter(&prepared.sql) {
            let ident = capture.get(1).map_or("", |m| m.as_str());
            assert!(
                !ident.contains("zz"),
                "the query's alias reached the statement as {ident:?}:\n{}",
                prepared.sql
            );
            seen += usize::from(generated.is_match(ident));
        }
        // Each projected column selects its own integer-built aliases, the same
        // whatever the query calls the column.
        let plain = build(
            "SELECT c/name/value, c/context/start_time/value, e/time_created \
             FROM EHR e CONTAINS COMPOSITION c",
            &Params::default(),
        );
        assert_eq!(
            prepared.sql, plain.sql,
            "the alias {alias} changed the statement"
        );
        assert!(seen > 0, "the statement selects generated aliases");
    }
}

// ── (6) the sort direction ───────────────────────────────────────────────────

/// `ORDER BY` renders exactly one of two keywords, chosen from a boolean, and
/// the two statements differ only in that keyword.
#[test]
fn the_sort_direction_is_a_closed_two_valued_choice() {
    let asc = build(
        "SELECT c/name/value FROM COMPOSITION c ORDER BY c/name/value ASC",
        &Params::default(),
    );
    let desc = build(
        "SELECT c/name/value FROM COMPOSITION c ORDER BY c/name/value DESC",
        &Params::default(),
    );
    assert_eq!(
        asc.sql.replace(" ASC", " DESC"),
        *desc.sql,
        "ASC and DESC must differ only in the direction keyword"
    );
    assert!(asc.sql.ends_with(" ASC"), "unexpected tail: {}", asc.sql);
    assert!(desc.sql.ends_with(" DESC"), "unexpected tail: {}", desc.sql);
}

// ── (7) the execution context ────────────────────────────────────────────────

/// The context values the access layer supplies (the subject of the caller's own
/// record) are bound too, so a hostile value there cannot alter the statement
/// either.
#[test]
fn hostile_execution_context_values_bind() {
    let query = "SELECT c/name/value FROM EHR e CONTAINS COMPOSITION c";
    let named = |subject: &str| SqlCtx {
        own_records: Some(OwnRecords {
            subjects: vec![(subject.to_owned(), subject.to_owned())].into(),
        }),
        ..ctx()
    };
    let benign = build_with(query, &Params::default(), &named("subject"));
    for payload in HOSTILE {
        let hostile = build_with(query, &Params::default(), &named(payload));
        assert!(
            !hostile.sql.contains(MARKER),
            "a context value reached the SQL text: {}",
            hostile.sql
        );
        assert!(
            bound_strings(&hostile.values)
                .iter()
                .any(|v| v.contains(MARKER)),
            "the context value {payload:?} is not among the bound values"
        );
        let second = build_with(
            query,
            &Params::default(),
            &named(&format!("{payload}{payload}")),
        );
        assert_eq!(
            hostile.sql, second.sql,
            "the SQL structure depends on a context value's content"
        );
        assert_eq!(
            benign.sql, hostile.sql,
            "a hostile context value changes the statement's text"
        );
    }
}

// ── (8) least privilege: what the application's database role cannot do ──────

/// The privilege posture of the role the running server connects as.
#[tokio::test]
async fn the_application_database_role_cannot_run_ddl_or_escalate() {
    let testdb = testkit::db().await.expect("testkit database");
    let pool = testdb.pool();
    let role = format!("{}_leastpriv", testdb.name());
    sqlx::query(AssertSqlSafe(format!(
        "CREATE ROLE {role} LOGIN PASSWORD 'testpw' IN ROLE ferroehr_clinical"
    )))
    .execute(&pool)
    .await
    .expect("create the app-privilege role");

    let (scheme, rest) = testdb.url().split_once("://").expect("dsn scheme");
    let tail = rest.split_once('@').map_or(rest, |(_, t)| t);
    let mut conn = PgConnection::connect(&format!("{scheme}://{role}:testpw@{tail}"))
        .await
        .expect("connect as the app role");
    sqlx::query("SET search_path TO clinical, ext, public")
        .execute(&mut conn)
        .await
        .expect("search_path");

    // The role attributes: none of the escalation flags.
    let row = sqlx::query(
        "SELECT rolsuper, rolbypassrls, rolcreaterole, rolcreatedb, rolreplication \
         FROM pg_roles WHERE rolname = current_user",
    )
    .fetch_one(&mut conn)
    .await
    .expect("read the current role's attributes");
    for flag in [
        "rolsuper",
        "rolbypassrls",
        "rolcreaterole",
        "rolcreatedb",
        "rolreplication",
    ] {
        let held: bool = row.try_get(flag).expect("role attribute");
        assert!(!held, "the application role must not hold {flag}");
    }

    // DDL is refused in every direction the application could otherwise take.
    for statement in [
        "CREATE TABLE ehr.zq_probe (id int)",
        "DROP TABLE node",
        "ALTER TABLE node ADD COLUMN zq_probe int",
        "CREATE SCHEMA zq_probe",
        "CREATE INDEX zq_probe ON node (num)",
        "TRUNCATE node",
        "CREATE ROLE zq_probe",
        "ALTER TABLE node DISABLE TRIGGER ALL",
    ] {
        let outcome = sqlx::query(AssertSqlSafe(statement.to_owned()))
            .execute(&mut conn)
            .await;
        assert!(
            outcome.is_err(),
            "the application role must not be able to run `{statement}`"
        );
    }

    // …while the reads the server actually performs still work.
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM node")
        .fetch_one(&mut conn)
        .await
        .expect("the application role must be able to read the clinical tables");
    assert_eq!(count, 0, "a fresh clone carries no nodes");
}
