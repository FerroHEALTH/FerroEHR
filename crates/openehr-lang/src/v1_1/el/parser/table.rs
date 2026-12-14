// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The decision tables of the EL parser.
//!
//! NOTE: FerroTASK #56: `ElParser.g4` files these under the `dl` prefix,
//! but LANG EL `master06-decision_tables.adoc` and the BMM
//! `EL_CASE_TABLE`/`EL_CONDITION_CHAIN` classes make them EL.

use crate::v1_1::el::parser::Parser;
use crate::v1_1::el::{ElBuilder, ElError};
use crate::v1_1::lexer::Token;

impl<B: ElBuilder> Parser<'_, '_, B> {
    /// `dlConditionTable : SYM_WHEN BLOCK_DELIM ( dlConditionBranch ',' )+
    /// ( dlConditionBranch | dlConditionDefaultBranch ) BLOCK_DELIM`.
    pub(super) fn parse_condition_table(&mut self) -> Result<B::Expr, ElError> {
        let at = self.at();
        self.pos += 1;
        self.expect(&Token::BlockDelim, "a '====' line after 'when'")?;
        let mut branches = Vec::new();
        let otherwise = loop {
            if self.eat(&Token::SymStar) {
                self.expect(&Token::SymArrow, "'->' after the default '*'")?;
                break Some(self.parse_expression()?);
            }
            let condition = self.parse_expression()?;
            self.expect(&Token::SymArrow, "'->' after a branch condition")?;
            let result = self.parse_expression()?;
            branches.push((condition, result));
            if !self.eat(&Token::SymComma) {
                break None;
            }
        };
        self.table_end(branches.len() + usize::from(otherwise.is_some()))?;
        self.builder.condition_table(branches, otherwise, at)
    }

    /// `dlGeneralCaseTable : SYM_CASE elExpression SYM_IN BLOCK_DELIM (
    /// dlGeneralCaseBranch ',' )+ ( dlGeneralCaseBranch |
    /// dlGeneralCaseDefaultBranch ) BLOCK_DELIM`, whose branches are
    /// `primitiveObject ':' elExpression`. Every `dlSimpleCaseTable` is one.
    pub(super) fn parse_case_table(&mut self) -> Result<B::Expr, ElError> {
        let at = self.at();
        self.pos += 1;
        let subject = self.parse_expression()?;
        self.expect(&Token::SymIn, "'in' after the case subject")?;
        self.expect(&Token::BlockDelim, "a '====' line after 'in'")?;
        let mut branches = Vec::new();
        let otherwise = loop {
            if self.eat(&Token::SymStar) {
                self.expect(&Token::SymColon, "':' after the default '*'")?;
                break Some(self.parse_expression()?);
            }
            let range = self.primitive_object()?;
            self.expect(&Token::SymColon, "':' after a branch value range")?;
            let result = self.parse_expression()?;
            branches.push((range, result));
            if !self.eat(&Token::SymComma) {
                break None;
            }
        };
        self.table_end(branches.len() + usize::from(otherwise.is_some()))?;
        self.builder.case_table(subject, branches, otherwise, at)
    }

    /// The closing `BLOCK_DELIM` of a decision table with `count` branches;
    /// the grammar's `( branch ',' )+ branch` needs at least two.
    fn table_end(&mut self, count: usize) -> Result<(), ElError> {
        self.expect(&Token::BlockDelim, "a '====' line closing the table")?;
        if count < 2 {
            return self.err("a decision table has at least two branches");
        }
        Ok(())
    }
}
