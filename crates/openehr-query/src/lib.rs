// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! openEHR QUERY (AQL 1.2.0, development): a hand-written lexer, parser, and AST over the
//! canonical ANTLR4 grammar vendored at `vendor/grammar/`, with no ANTLR
//! runtime dependency. AQL has no BMM meta-model, so this crate is written by
//! hand against the grammar and tested against `vendor/examples/`.
//!
//! The crate stops at the AST: [`lexer`] tokenizes `AqlLexer.g4` with `logos`,
//! [`ast`] carries one type per `AqlParser.g4` rule, and [`parser`] builds an
//! [`ast::SelectQuery`] with `chumsky`. [`visit`] walks and rewrites the tree,
//! [`bind`] substitutes ITS-REST `query_parameters` into it, and [`printer`]
//! renders it back to AQL text. Query execution lives in the application.

// Doctests are copy-paste templates: they must use `?`, never unwrap
// (C-QUESTION-MARK, https://rust-lang.github.io/api-guidelines/documentation.html#c-question-mark).
#![doc(test(attr(deny(warnings))))]
pub mod ast;
pub mod bind;
#[cfg(feature = "federation")]
pub mod federation;
pub mod lexer;
pub mod parser;
pub mod printer;
pub mod visit;

/// The openEHR specification version this crate implements.
///
/// AQL 1.2.0 is the development text (QUERY amendment record, "Release 1.2.0,
/// unreleased"): the grammar of 1.1.0 with the version predicates described and
/// `LATEST_VERSION` as the default of a `VERSION` without one (SPECQUERY-38).
pub const SPEC_VERSION: &str = "1.2.0";
