// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The federation directive: lifted out of `FROM` at the token level, the
//! remainder strict AQL, the directive printed back only on request.

#![allow(
    clippy::panic,
    clippy::panic_in_result_fn,
    reason = "integration-test assertions inside Result-returning tests, the shape testing.md prefers"
)]

use openehr_query::federation::{DirectiveKind, parse_federated, to_federated_aql};
use openehr_query::parser::{ParseError, parse_str};
use openehr_query::printer::to_aql;

use crate::corpus::standard_queries;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn ids(written: &[&str]) -> Vec<String> {
    written.iter().map(|id| (*id).to_owned()).collect()
}

#[test]
fn an_endpoint_directive_is_lifted_out_of_the_from_clause() -> TestResult {
    let src = r#"SELECT p/id AS endpoint_id, c/uid/value AS composition_id
        FROM ENDPOINT p [ "node_1", "node_2", 'node_3' ] CONTAINS EHR e CONTAINS COMPOSITION c
        WHERE e/ehr_status/subject/external_ref/id/value = '12345'"#;
    let federated = parse_federated(src)?;
    let directive = federated.directive.as_ref().ok_or("a directive")?;
    assert_eq!(directive.kind, DirectiveKind::Endpoint);
    assert_eq!(directive.variable.as_deref(), Some("p"));
    assert_eq!(directive.ids, Some(ids(&["node_1", "node_2", "node_3"])));
    let written = directive.span.bytes().and_then(|b| src.get(b));
    assert_eq!(
        written,
        Some(r#"ENDPOINT p [ "node_1", "node_2", 'node_3' ]"#)
    );
    let node_side = to_aql(&federated.query, None);
    assert!(!node_side.contains("ENDPOINT"));
    assert_eq!(
        federated.query,
        parse_str(
            "SELECT p/id AS endpoint_id, c/uid/value AS composition_id \
             FROM EHR e CONTAINS COMPOSITION c \
             WHERE e/ehr_status/subject/external_ref/id/value = '12345'"
        )?
    );
    Ok(())
}

#[test]
fn an_organisation_directive_needs_no_variable_and_ignores_case() -> TestResult {
    let federated = parse_federated(
        r#"SELECT c/uid/value FROM organisation ["org-a"] CONTAINS EHR e CONTAINS COMPOSITION c"#,
    )?;
    let directive = federated.directive.as_ref().ok_or("a directive")?;
    assert_eq!(directive.kind, DirectiveKind::Organisation);
    assert_eq!(directive.variable, None);
    assert_eq!(directive.ids, Some(ids(&["org-a"])));
    assert_eq!(
        to_aql(&federated.query, None),
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c"
    );
    Ok(())
}

/// Federation Tier with AQL 1.1.0, §8.1 `listless-directive` and the second
/// example of §8.3: without a list the directive binds its alias and selects
/// no nodes, and the node query is the one written without it.
#[test]
fn a_listless_endpoint_directive_binds_its_alias_and_lists_nothing() -> TestResult {
    let src = "SELECT p/id AS endpoint_id, p/organisation AS organisation, c/uid/value \
        FROM ENDPOINT p CONTAINS EHR e CONTAINS COMPOSITION c \
        WHERE e/ehr_status/subject/external_ref/id/value = '12345'";
    let federated = parse_federated(src)?;
    let directive = federated.directive.as_ref().ok_or("a directive")?;
    assert_eq!(directive.kind, DirectiveKind::Endpoint);
    assert_eq!(directive.variable.as_deref(), Some("p"));
    assert_eq!(directive.ids, None);
    let written = directive.span.bytes().and_then(|b| src.get(b));
    assert_eq!(written, Some("ENDPOINT p"));
    assert_eq!(
        federated.query,
        parse_str(
            "SELECT p/id AS endpoint_id, p/organisation AS organisation, c/uid/value \
             FROM EHR e CONTAINS COMPOSITION c \
             WHERE e/ehr_status/subject/external_ref/id/value = '12345'"
        )?
    );
    let printed = to_federated_aql(&federated);
    assert!(
        printed.contains("FROM ENDPOINT p CONTAINS EHR e"),
        "{printed}"
    );
    assert!(!printed.contains('['), "{printed}");
    assert_eq!(parse_federated(&printed)?, federated, "via {printed}");
    Ok(())
}

/// Federation Tier with AQL 1.1.0, §8.1 and N10: a list-less `ORGANISATION`
/// parses as its own kind, so the gateway can name why it refuses it with
/// `400`.
#[test]
fn a_listless_organisation_directive_parses_for_the_gateway_to_refuse() -> TestResult {
    let federated =
        parse_federated("SELECT o/id FROM ORGANISATION o CONTAINS EHR e CONTAINS COMPOSITION c")?;
    let directive = federated.directive.as_ref().ok_or("a directive")?;
    assert_eq!(directive.kind, DirectiveKind::Organisation);
    assert_eq!(directive.variable.as_deref(), Some("o"));
    assert_eq!(directive.ids, None);
    Ok(())
}

/// Federation Tier with AQL 1.1.0, §8.1 `directive-form`: "A list that is
/// present MUST be non-empty", so `[ ]` stays a fault, list-less form or not;
/// and a list-less directive without an alias binds nothing.
#[test]
fn an_empty_list_or_a_listless_directive_without_an_alias_is_a_syntax_error() {
    let cases = [
        ("SELECT p/id FROM ENDPOINT p [ ] CONTAINS EHR e", "]"),
        ("SELECT c FROM ENDPOINT [ ] CONTAINS EHR e", "]"),
        ("SELECT c FROM ORGANISATION o [ ] CONTAINS EHR e", "]"),
        ("SELECT c FROM ENDPOINT CONTAINS EHR e", "CONTAINS"),
        ("SELECT c FROM ORGANISATION CONTAINS EHR e", "CONTAINS"),
        ("SELECT p/id FROM ENDPOINT p EHR e", "EHR"),
    ];
    for (src, at) in cases {
        let Err(ParseError::Syntax { faults }) = parse_federated(src) else {
            panic!("refused: {src}");
        };
        let located = faults
            .first()
            .and_then(|f| f.bytes.clone())
            .and_then(|b| src.get(b));
        assert_eq!(located, Some(at), "located in: {src}");
    }
}

#[test]
fn a_directive_inside_a_string_literal_is_a_string() -> TestResult {
    let src = r#"SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c WHERE c/name/value = 'FROM ENDPOINT p ["node_1"]'"#;
    let federated = parse_federated(src)?;
    assert_eq!(federated.directive, None);
    assert_eq!(federated.query, parse_str(src)?);
    Ok(())
}

#[test]
fn every_corpus_query_parses_as_it_does_without_the_feature() -> Result<(), ParseError> {
    for src in standard_queries() {
        let federated = parse_federated(&src)?;
        assert_eq!(federated.directive, None, "no directive in: {src}");
        assert_eq!(federated.query, parse_str(&src)?);
        assert_eq!(to_federated_aql(&federated), to_aql(&federated.query, None));
    }
    Ok(())
}

#[test]
fn a_federated_query_prints_back_and_reparses_to_itself() -> TestResult {
    let federated = parse_federated(
        r#"SELECT c FROM ENDPOINT p ["it's", "n2"] CONTAINS (EHR e CONTAINS COMPOSITION c OR EHR f)"#,
    )?;
    let printed = to_federated_aql(&federated);
    assert_eq!(parse_federated(&printed)?, federated, "via {printed}");
    Ok(())
}

#[test]
fn a_malformed_directive_is_a_located_syntax_error() {
    let cases = [
        ("SELECT c FROM ENDPOINT p [ ] CONTAINS EHR e", "]"),
        (r#"SELECT c FROM ENDPOINT p [ "n1", ] CONTAINS EHR e"#, "]"),
        ("SELECT c FROM ENDPOINT p [ n1 ] CONTAINS EHR e", "n1"),
        (r#"SELECT c FROM ENDPOINT p [ "n1" EHR e"#, "EHR"),
        (r#"SELECT c FROM ENDPOINT p [ "n1" ] EHR e"#, "EHR"),
        (
            r#"SELECT c FROM ENDPOINT p [ "n1" ] NOT CONTAINS EHR e"#,
            "NOT",
        ),
        ("SELECT c FROM ENDPOINT p", ""),
    ];
    for (src, at) in cases {
        let Err(ParseError::Syntax { faults }) = parse_federated(src) else {
            panic!("refused: {src}");
        };
        let located = faults
            .first()
            .and_then(|f| f.bytes.clone())
            .and_then(|b| src.get(b));
        assert_eq!(located, Some(at), "located in: {src}");
    }
}

#[test]
fn the_strict_parser_still_refuses_the_directive() {
    assert!(parse_str(r#"SELECT c FROM ENDPOINT p ["n1", "n2"] CONTAINS EHR e"#).is_err());
}

/// A column path renders with its variable kept for a federated result set,
/// so two variables of one class stay apart, while the stripped form FerroEHR's
/// own result set uses is unchanged (#3782).
#[test]
fn a_column_path_keeps_its_variable_beside_the_stripped_form() -> TestResult {
    use openehr_query::ast::ColumnExpr;
    let query = parse_str(
        "SELECT c1/uid/value, c2/uid/value, \
         c1/content[openEHR-EHR-OBSERVATION.minimal.v1]/name/value, e \
         FROM EHR e CONTAINS (COMPOSITION c1 AND COMPOSITION c2)",
    )?;
    let paths: Vec<(String, String)> = query
        .select
        .columns
        .iter()
        .filter_map(|column| match &column.column {
            ColumnExpr::Path(p) => Some((p.column_path_with_variable(), p.column_path_text())),
            _ => None,
        })
        .collect();
    assert_eq!(
        paths,
        [
            ("c1/uid/value".to_owned(), "/uid/value".to_owned()),
            ("c2/uid/value".to_owned(), "/uid/value".to_owned()),
            (
                "c1/content[openEHR-EHR-OBSERVATION.minimal.v1]/name/value".to_owned(),
                "/content[openEHR-EHR-OBSERVATION.minimal.v1]/name/value".to_owned()
            ),
            ("e".to_owned(), "/".to_owned()),
        ]
    );
    Ok(())
}
