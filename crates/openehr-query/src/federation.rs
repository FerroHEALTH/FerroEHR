// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The federation-only `FROM ENDPOINT` / `ORGANISATION` directive, separated
//! from a query before the strict AQL 1.1.0 parse.
//!
//! ```text
//! fromClause : FROM directive CONTAINS containsExpr | FROM containsExpr
//! directive  : (ENDPOINT | ORGANISATION) IDENTIFIER? nodeList
//!            | (ENDPOINT | ORGANISATION) IDENTIFIER
//! nodeList   : '[' STRING (',' STRING)* ']'
//! ```
//!
//! The list is optional and, when written, non-empty (Federation Tier with AQL
//! 1.1.0, §8.1 `directive-form`). A list-less directive only binds its alias
//! (§8.1 `listless-directive`), so it needs one. A list-less `ORGANISATION`
//! parses, with [`Directive::ids`] absent, so a gateway can name the reason
//! §8.1 and N10 make it refuse that form with `400`.
//!
//! # Examples
//!
//! ```
//! use openehr_query::federation::{DirectiveKind, parse_federated};
//! use openehr_query::printer::to_aql;
//!
//! let federated = parse_federated(
//!     r#"SELECT c/uid/value FROM ENDPOINT p ["node_1", "node_2"] CONTAINS EHR e CONTAINS COMPOSITION c"#,
//! )?;
//! let directive = federated.directive.as_ref().ok_or("no directive")?;
//! assert_eq!(directive.kind, DirectiveKind::Endpoint);
//! assert_eq!(directive.ids.as_deref(), Some(["node_1", "node_2"].map(String::from).as_slice()));
//! assert_eq!(to_aql(&federated.query, None), "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

// NOTE: Federation Tier with AQL 1.1.0, §8.1 `directive-form`: the directive
// is a federation-only extension of AQL, which the strict parser refuses.

use std::fmt::Write as _;

use crate::ast::{SelectQuery, Span};
use crate::lexer::{SpannedTokens, Token, lex_spanned};
use crate::parser::{ParseError, SyntaxFault, parse_spanned, unquote};
use crate::printer::{escape_string, to_aql};

/// Which node selector a directive is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectiveKind {
    /// `ENDPOINT` — the listed identifiers name endpoints.
    Endpoint,
    /// `ORGANISATION` — the listed identifiers name organisations, each
    /// standing for the endpoints it manages.
    Organisation,
}

/// A `FROM ENDPOINT` / `ORGANISATION` directive.
#[derive(Debug, Clone, PartialEq)]
pub struct Directive {
    /// The selector.
    pub kind: DirectiveKind,
    /// The variable the directive binds (`p` in `ENDPOINT p [ … ]`), always
    /// present when the list is absent.
    pub variable: Option<String>,
    /// The listed identifiers, decoded, in the order written, never empty; or
    /// `None` for a list-less directive, which selects no nodes (Federation
    /// Tier with AQL 1.1.0, §8.1 `listless-directive`).
    pub ids: Option<Vec<String>>,
    /// Where the directive was written, keyword to its last token (the closing
    /// bracket, or the variable of a list-less directive).
    pub span: Span,
}

/// A query as a federation gateway receives it: the directive, when the query
/// carries one, and the strict AQL query that remains.
#[derive(Debug, Clone, PartialEq)]
pub struct Federated {
    /// The directive, or `None` for a query without one.
    pub directive: Option<Directive>,
    /// The query with the directive and its `CONTAINS` removed.
    pub query: SelectQuery,
}

/// Lexes `src`, lifts a leading `FROM` directive out, and parses the rest as
/// strict AQL.
///
/// # Errors
/// [`ParseError::Lex`] when `src` does not tokenize, and [`ParseError::Syntax`]
/// when the directive is malformed (an empty or unterminated list, an
/// identifier that is not a string, neither a list nor a variable, no
/// `CONTAINS` after it) or the remaining query is not AQL.
pub fn parse_federated(src: &str) -> Result<Federated, ParseError> {
    let stream = lex_spanned(src)?;
    let Some(from) = stream.tokens().iter().position(|t| *t == Token::From) else {
        return parse_spanned(&stream).map(|query| Federated {
            directive: None,
            query,
        });
    };
    let keyword = from.saturating_add(1);
    let kind = match stream.tokens().get(keyword) {
        Some(Token::Identifier(word)) if word.eq_ignore_ascii_case("endpoint") => {
            DirectiveKind::Endpoint
        }
        Some(Token::Identifier(word)) if word.eq_ignore_ascii_case("organisation") => {
            DirectiveKind::Organisation
        }
        _ => {
            return parse_spanned(&stream).map(|query| Federated {
                directive: None,
                query,
            });
        }
    };
    let (directive, contains) = directive(&stream, kind, keyword)?;
    let query = parse_spanned(&stream.without(keyword..contains.saturating_add(1)))?;
    Ok(Federated {
        directive: Some(directive),
        query,
    })
}

/// Reads the directive starting at token `keyword`, returning it and the index
/// of the `CONTAINS` that ends it.
fn directive(
    stream: &SpannedTokens,
    kind: DirectiveKind,
    keyword: usize,
) -> Result<(Directive, usize), ParseError> {
    let tokens = stream.tokens();
    let mut at = keyword.saturating_add(1);
    let variable = match tokens.get(at) {
        Some(Token::Identifier(name)) => {
            at = at.saturating_add(1);
            Some(name.clone())
        }
        _ => None,
    };
    let (ids, last) = match tokens.get(at) {
        Some(Token::Contains(_)) if variable.is_some() => (None, at.saturating_sub(1)),
        _ => {
            let (ids, close) = node_list(stream, at)?;
            (Some(ids), close)
        }
    };
    let contains = last.saturating_add(1);
    if !matches!(stream.tokens().get(contains), Some(Token::Contains(_))) {
        return Err(fault(stream, contains));
    }
    let directive = Directive {
        kind,
        variable,
        ids,
        span: Span::new(stream.byte_span(&(keyword..last.saturating_add(1)))),
    };
    Ok((directive, contains))
}

/// Reads the non-empty node list opening at token `open`, returning its
/// decoded identifiers and the index of its closing bracket.
fn node_list(stream: &SpannedTokens, open: usize) -> Result<(Vec<String>, usize), ParseError> {
    let tokens = stream.tokens();
    if tokens.get(open) != Some(&Token::LeftBracket) {
        return Err(fault(stream, open));
    }
    let mut ids = Vec::new();
    let mut at = open;
    loop {
        at = at.saturating_add(1);
        match tokens.get(at) {
            Some(Token::String(raw)) => ids.push(unquote(raw)),
            _ => return Err(fault(stream, at)),
        }
        at = at.saturating_add(1);
        match tokens.get(at) {
            Some(Token::Comma) => {}
            Some(Token::RightBracket) => return Ok((ids, at)),
            _ => return Err(fault(stream, at)),
        }
    }
}

/// The syntax error for the token at `at`, located in the source.
fn fault(stream: &SpannedTokens, at: usize) -> ParseError {
    let tokens = at..at.saturating_add(1);
    ParseError::Syntax {
        faults: vec![SyntaxFault {
            bytes: Some(stream.byte_span(&tokens)),
            found: stream.tokens().get(at).cloned(),
            tokens,
        }],
    }
}

/// Renders a federated query: the directive, when there is one, in front of
/// the remaining query's containment expression.
#[must_use]
pub fn to_federated_aql(federated: &Federated) -> String {
    let Some(directive) = &federated.directive else {
        return to_aql(&federated.query, None);
    };
    let mut prefix = String::from(match directive.kind {
        DirectiveKind::Endpoint => "ENDPOINT",
        DirectiveKind::Organisation => "ORGANISATION",
    });
    if let Some(variable) = &directive.variable {
        let _ = write!(prefix, " {variable}");
    }
    if let Some(ids) = &directive.ids {
        prefix.push_str(" [");
        for (i, id) in ids.iter().enumerate() {
            if i > 0 {
                prefix.push_str(", ");
            }
            let _ = write!(prefix, "'{}'", escape_string(id));
        }
        prefix.push(']');
    }
    prefix.push_str(" CONTAINS ");
    to_aql(&federated.query, Some(&prefix))
}
