// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Expression Language parser (`openehr_lang::v1_1::el`): EL text arrives
//! inside uploaded artefacts (BMM schema assertions, Task Planning conditions
//! and decision values), so its lexer and parser read attacker-controlled
//! bytes.
//!
//! The entry point runs on every input under a builder that keeps nothing,
//! then the crate's tree builder, the type checker and the evaluator run
//! over it.

#![no_main]

use libfuzzer_sys::fuzz_target;
use openehr_lang::v1_1::el::ast::parse_expression;
use openehr_lang::v1_1::el::check::check;
use openehr_lang::v1_1::el::eval::evaluate;
use openehr_lang::v1_1::el::value::{ElEvalError, ElValue, ValueEnv, ValueScope};
use openehr_lang::v1_1::el::types::{ElType, Scope, TypeEnv};
use openehr_lang::v1_1::el::{
    ElBuilder, ElError, ElLiteral, ElMatcher, ElOperator, ElPrimitive, parse_expression_with,
};

/// A builder that accepts every production and builds nothing.
struct Discard;

impl ElBuilder for Discard {
    type Expr = ();

    fn literal(&mut self, _: ElLiteral, _: usize) -> Result<(), ElError> {
        Ok(())
    }
    fn self_ref(&mut self, _: usize) -> Result<(), ElError> {
        Ok(())
    }
    fn result_ref(&mut self, _: usize) -> Result<(), ElError> {
        Ok(())
    }
    fn bound_variable(&mut self, _: &str, _: usize) -> Result<(), ElError> {
        Ok(())
    }
    fn type_ref(&mut self, _: &str, _: usize) -> Result<(), ElError> {
        Ok(())
    }
    fn feature_ref(
        &mut self,
        _: Option<()>,
        _: &str,
        _: Option<Vec<()>>,
        _: usize,
    ) -> Result<(), ElError> {
        Ok(())
    }
    fn binary(&mut self, _: ElOperator, _: (), _: (), _: usize) -> Result<(), ElError> {
        Ok(())
    }
    fn unary(&mut self, _: ElOperator, _: (), _: usize) -> Result<(), ElError> {
        Ok(())
    }
    fn attached(&mut self, _: (), _: usize) -> Result<(), ElError> {
        Ok(())
    }
    fn quantified(&mut self, _: bool, _: &str, _: (), _: (), _: usize) -> Result<(), ElError> {
        Ok(())
    }
    fn conditional(&mut self, _: (), _: (), _: (), _: usize) -> Result<(), ElError> {
        Ok(())
    }
    fn tuple(&mut self, _: Vec<()>, _: usize) -> Result<(), ElError> {
        Ok(())
    }
    fn structure(&mut self, _: ElPrimitive, _: usize) -> Result<(), ElError> {
        Ok(())
    }
    fn matches(&mut self, _: (), _: ElMatcher, _: usize) -> Result<(), ElError> {
        Ok(())
    }
    fn condition_table(
        &mut self,
        _: Vec<((), ())>,
        _: Option<()>,
        _: usize,
    ) -> Result<(), ElError> {
        Ok(())
    }
    fn case_table(
        &mut self,
        _: (),
        _: Vec<(ElPrimitive, ())>,
        _: Option<()>,
        _: usize,
    ) -> Result<(), ElError> {
        Ok(())
    }
}

/// An environment that types every name as `Integer`, so the checker walks
/// the whole tree.
struct Nothing;

impl TypeEnv for Nothing {
    fn feature(&self, _: Scope<'_>, _: &str, _: Option<&[ElType]>) -> Option<ElType> {
        Some(ElType::Integer)
    }
}

impl ValueEnv for Nothing {
    fn feature(
        &self,
        _: ValueScope<'_>,
        _: &str,
        _: Option<&[Option<ElValue>]>,
        _: usize,
    ) -> Result<Option<ElValue>, ElEvalError> {
        Ok(Some(ElValue::Integer(1)))
    }
}

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let _ = parse_expression_with(text, &mut Discard);
    if let Ok(expr) = parse_expression(text) {
        let _ = check(&expr, &Nothing);
        let _ = evaluate(&expr, &Nothing);
    }
});
