// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The AQL page's props: the check of a query with the CDR's own parser,
//! its diagnostics at their lines and columns, and the patients a result
//! names.

use openehr_query::lexer::{Token, lex_spanned};
use openehr_query::parser::{ParseError, SyntaxFault, parse_spanned};
use serde::Serialize;

use crate::cdr::patients::NameUnknown;
use crate::cdr::record_subject::RecordSubject;

/// What a diagnostic found wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Fault {
    /// Text that is no AQL token.
    Token,
    /// A token where the grammar takes none of its kind.
    Unexpected,
    /// The query ends where the grammar needs more.
    Ended,
    /// Brackets, `CONTAINS` or an expression nested deeper than the parser
    /// takes.
    TooDeep,
}

/// One place where the AQL leaves its grammar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    /// What is wrong there.
    pub fault: Fault,
    /// The line, from one.
    pub line: usize,
    /// The column on that line, from one, in characters.
    pub column: usize,
    /// The text found there, when there is any.
    pub found: Option<String>,
}

/// The check of one AQL text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Checked {
    /// Every place the text leaves the grammar; none for valid AQL.
    pub diagnostics: Vec<Diagnostic>,
    /// The `$` parameters, without their `$`, each once in order.
    pub parameters: Vec<String>,
    /// Whether the query carries its own `LIMIT` or `TOP`, so a run sends
    /// no window of its own.
    pub windowed: bool,
    /// Whether that is a `TOP`, which no `fetch` goes with.
    pub topped: bool,
    /// Whether the query orders its rows, so that its pages follow each other.
    pub ordered: bool,
}

/// The line and the column, both from one, of byte `at` of `source`.
fn place(source: &str, at: usize) -> (usize, usize) {
    // NOTE: a byte inside a character is legitimately rounded down to the character holding it.
    let before = (0..=at.min(source.len()))
        .rev()
        .find_map(|end| source.get(..end))
        .unwrap_or_default();
    let line = before.matches('\n').count().saturating_add(1);
    let column = before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count()
        .saturating_add(1);
    (line, column)
}

/// The diagnostic of `fault` at bytes `bytes` of `source`.
fn at(source: &str, fault: Fault, bytes: Option<std::ops::Range<usize>>) -> Diagnostic {
    let bytes = bytes.unwrap_or(source.len()..source.len());
    let (line, column) = place(source, bytes.start);
    let found = source
        .get(bytes)
        .map(str::to_owned)
        .filter(|text| !text.is_empty());
    Diagnostic {
        fault,
        line,
        column,
        found,
    }
}

/// The diagnostic of one syntax fault of `source`.
fn syntax(source: &str, fault: &SyntaxFault) -> Diagnostic {
    match fault.found {
        Some(_) => at(source, Fault::Unexpected, fault.bytes.clone()),
        None => at(source, Fault::Ended, None),
    }
}

/// The `$` parameters of `tokens`, without their `$`, each once in order.
fn parameters(tokens: &[Token]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for token in tokens {
        if let Token::Parameter(name) = token {
            let bare = name.trim_start_matches('$').to_owned();
            if !names.contains(&bare) {
                names.push(bare);
            }
        }
    }
    names
}

/// The `$` parameters `source` uses, without their `$`, each once in the
/// order they first appear; a text that does not lex names none.
#[must_use]
pub fn parameters_of(source: &str) -> Vec<String> {
    // NOTE: a text the lexer refuses legitimately names no parameter; its check says why.
    lex_spanned(source).map_or_else(|_| Vec::new(), |tokens| parameters(tokens.tokens()))
}

/// Checks `source` with the CDR's own AQL parser (`openehr-query`, the
/// grammar of AQL 1.1.0).
#[must_use]
pub fn check(source: &str) -> Checked {
    let tokens = match lex_spanned(source) {
        Ok(tokens) => tokens,
        Err(error) => {
            return Checked {
                diagnostics: vec![at(source, Fault::Token, Some(error.span))],
                ..Checked::default()
            };
        }
    };
    let names = parameters(tokens.tokens());
    match parse_spanned(&tokens) {
        Ok(query) => Checked {
            diagnostics: Vec::new(),
            parameters: names,
            windowed: query.limit.is_some() || query.select.top.is_some(),
            topped: query.select.top.is_some(),
            ordered: !query.order_by.is_empty(),
        },
        Err(ParseError::Syntax { faults }) => Checked {
            diagnostics: faults.iter().map(|fault| syntax(source, fault)).collect(),
            parameters: names,
            ..Checked::default()
        },
        Err(ParseError::TooDeep { at: fault, .. }) => Checked {
            diagnostics: vec![at(source, Fault::TooDeep, fault.bytes)],
            parameters: names,
            ..Checked::default()
        },
        Err(ParseError::Lex(error)) => Checked {
            diagnostics: vec![at(source, Fault::Token, Some(error.span))],
            parameters: names,
            ..Checked::default()
        },
    }
}

/// A patient a result names by an EHR id: name, birth date and sex.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Named {
    /// The EHR id the result holds.
    pub ehr_id: String,
    /// The subject's name.
    pub name: Option<String>,
    /// Why the CDR names nobody, when its `PERSON` holds a name.
    pub name_unknown: Option<NameUnknown>,
    /// The subject's date of birth.
    pub birth_date: Option<String>,
    /// The subject's sex.
    pub sex: Option<String>,
}

impl std::fmt::Debug for Named {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Named").finish_non_exhaustive()
    }
}

impl From<RecordSubject> for Named {
    fn from(patient: RecordSubject) -> Self {
        Self {
            ehr_id: patient.ehr_id.to_string(),
            name: patient.name,
            name_unknown: patient.name_unknown,
            birth_date: patient.birth_date,
            sex: patient.sex,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Fault, check, parameters_of};

    #[test]
    fn the_parameters_are_named_once_in_order_and_a_string_holds_none() {
        let aql = "SELECT c FROM EHR e[ehr_id/value = $ehr_id] CONTAINS COMPOSITION c \
                   WHERE c/name/value = '$not' AND c/context/start_time/value >= $since \
                   AND e/ehr_id/value = $ehr_id";
        assert_eq!(parameters_of(aql), vec!["ehr_id", "since"]);
    }

    #[test]
    fn a_text_that_does_not_lex_names_no_parameter() {
        assert_eq!(parameters_of("SELECT 'unclosed"), Vec::<String>::new());
    }

    #[test]
    fn valid_aql_names_its_parameters_and_no_diagnostic() {
        let checked = check(
            "SELECT c/uid/value FROM EHR e[ehr_id/value = $ehr_id] CONTAINS COMPOSITION c \
             WHERE c/context/start_time/value >= $since",
        );
        assert_eq!(checked.diagnostics, Vec::new());
        assert_eq!(checked.parameters, vec!["ehr_id", "since"]);
        assert!(!checked.windowed, "the query carries no window");
    }

    #[test]
    fn a_limit_is_the_query_s_own_window() {
        let limited = check("SELECT c FROM COMPOSITION c LIMIT 10");
        assert!(limited.windowed && !limited.topped && !limited.ordered);
        let topped = check("SELECT TOP 10 c FROM COMPOSITION c ORDER BY c/name/value");
        assert!(topped.windowed && topped.topped && topped.ordered);
    }

    #[test]
    fn a_misspelled_keyword_is_placed_at_its_line_and_column() {
        let checked = check("SELECT c\nFORM COMPOSITION c");
        let first = checked.diagnostics.first().expect("a diagnostic");
        assert_eq!(first.fault, Fault::Unexpected);
        assert_eq!((first.line, first.column), (2, 1));
        assert_eq!(first.found.as_deref(), Some("FORM"));
    }

    #[test]
    fn a_query_that_ends_early_says_so() {
        let checked = check("SELECT c FROM");
        let first = checked.diagnostics.first().expect("a diagnostic");
        assert_eq!(first.fault, Fault::Ended);
        assert_eq!(first.found, None);
    }

    #[test]
    fn text_that_is_no_token_is_placed_after_a_multibyte_character() {
        let checked = check("SELECT 'é' FROM COMPOSITION c WHERE c ~ 1");
        let first = checked.diagnostics.first().expect("a diagnostic");
        assert_eq!(first.fault, Fault::Token);
        assert_eq!(first.line, 1);
        assert_eq!(first.column, 39);
    }
}
