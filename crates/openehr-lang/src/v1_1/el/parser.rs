// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: Apache-2.0

//! The EL recursive-descent parser, generic over an [`ElBuilder`].
//!
//! Grammar: `crates/openehr-lang/vendor/grammar/v1_1/ElParser.g4` at
//! openEHR-antlr4 `767ce213` (the normative EL syntax;
//! `docs/specs/openehr/LANG/docs/EL/masterAppA-syntax.adoc` is an include of
//! it), with the primitive productions of its imports `PrimitiveValuesParser.g4`
//! and `Cadl2PrimitiveConstraintsParser.g4`. Precedence comes from the EL
//! operator tables, see [`crate::v1_1::el::parse_expression_with`].

use crate::nesting::{Nested, Nesting, NestingExceeded};
use crate::v1_1::el::{ElBuilder, ElError, ElLiteral, ElOperator};
use crate::v1_1::lexer::{Spanned, Token};

/// The parser cursor over a lexed token slice, driving a `&mut B` builder.
pub(crate) struct Parser<'a, 'b, B: ElBuilder> {
    src: &'a str,
    toks: &'a [Spanned],
    pos: usize,
    builder: &'b mut B,
    nesting: Nesting,
}

impl<'a, 'b, B: ElBuilder> Parser<'a, 'b, B> {
    pub(crate) fn new(src: &'a str, toks: &'a [Spanned], builder: &'b mut B) -> Self {
        Self {
            src,
            toks,
            pos: 0,
            builder,
            nesting: Nesting::ROOT,
        }
    }
}

impl<B: ElBuilder> Nested for Parser<'_, '_, B> {
    type Error = ElError;

    fn nesting_mut(&mut self) -> &mut Nesting {
        &mut self.nesting
    }

    fn too_deep(&self, exceeded: NestingExceeded) -> ElError {
        ElError::NestingTooDeep {
            at: self.at(),
            limit: exceeded.limit,
        }
    }
}

impl<B: ElBuilder> Parser<'_, '_, B> {
    // ── cursor helpers ────────────────────────────────────────────────────
    fn peek_at(&self, ahead: usize) -> Option<&Token> {
        self.toks.get(self.pos + ahead).map(|s| &s.token)
    }

    fn at(&self) -> usize {
        self.toks
            .get(self.pos)
            .map_or(self.src.len(), |s| s.span.start)
    }

    fn eat(&mut self, want: &Token) -> bool {
        if self.peek_at(0) == Some(want) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, want: &Token, what: &str) -> Result<(), ElError> {
        if self.eat(want) {
            Ok(())
        } else {
            self.err(format!("expected {what}"))
        }
    }

    fn err<T>(&self, message: impl Into<String>) -> Result<T, ElError> {
        Err(self.parse_err(message))
    }

    fn unsupported<T>(&self, message: impl Into<String>) -> Result<T, ElError> {
        Err(ElError::Unsupported {
            at: self.at(),
            message: message.into(),
        })
    }

    /// A positional parse diagnostic at the current token.
    ///
    /// NOTE: a `FromStr` failure folded into `message` by a caller stays
    /// flattened rather than carried as a source (RFC 0201) — the located
    /// message IS the answer a grammar diagnostic exists to give.
    fn parse_err(&self, message: impl Into<String>) -> ElError {
        ElError::Parse {
            at: self.at(),
            message: message.into(),
        }
    }

    /// `elExpression` over the whole input.
    pub(crate) fn parse_whole_expression(&mut self) -> Result<B::Expr, ElError> {
        if self.peek_at(0).is_none() {
            return self.err("expected an expression, found empty input");
        }
        let expr = self.parse_expression()?;
        if self.peek_at(0).is_some() {
            return self.err("unexpected trailing input after the expression");
        }
        Ok(expr)
    }

    /// `elExpression : elExprTernary | elTuple`. Every nested sub-expression
    /// re-enters here, so this is where nesting is counted.
    fn parse_expression(&mut self) -> Result<B::Expr, ElError> {
        self.nested(|parser| {
            if parser.peek_at(0) == Some(&Token::LBracket) && parser.bracket_is_whole_expression() {
                parser.parse_tuple()
            } else {
                parser.parse_ternary()
            }
        })
    }

    /// Whether the `[ … ]` group at the cursor ends where an `elExpression`
    /// ends, so it is an `elTuple` rather than the start of an operator
    /// expression over a primitive array.
    fn bracket_is_whole_expression(&self) -> bool {
        let mut depth = 0usize;
        let mut index = self.pos;
        while let Some(entry) = self.toks.get(index) {
            match entry.token {
                Token::LBracket | Token::LParen | Token::LCurly => depth += 1,
                Token::RBracket | Token::RParen | Token::RCurly => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return !self
                            .toks
                            .get(index + 1)
                            .is_some_and(|next| continues_an_operator_expression(&next.token));
                    }
                }
                _ => {}
            }
            index += 1;
        }
        true
    }

    /// `elTuple : '[' elExpression ( ',' elExpression )+ ']'`.
    fn parse_tuple(&mut self) -> Result<B::Expr, ElError> {
        let at = self.at();
        self.pos += 1;
        let mut items = vec![self.parse_expression()?];
        while self.eat(&Token::SymComma) {
            items.push(self.parse_expression()?);
        }
        self.expect(&Token::RBracket, "']' closing a tuple")?;
        if items.len() < 2 {
            return Err(ElError::Parse {
                at,
                message: "a tuple needs at least two items".to_owned(),
            });
        }
        self.builder.tuple(items, at)
    }

    /// `elExprTernary : elExprImplies ( '?' elSimpleTerminal ':'
    /// elSimpleTerminal )?`.
    fn parse_ternary(&mut self) -> Result<B::Expr, ElError> {
        let condition = self.parse_implies()?;
        if self.peek_at(0) != Some(&Token::SymInterrogation) {
            return Ok(condition);
        }
        let at = self.at();
        self.pos += 1;
        let then = self.parse_simple_terminal()?;
        self.expect(&Token::SymColon, "':' between the two results of '?'")?;
        let otherwise = self.parse_simple_terminal()?;
        self.builder.conditional(condition, then, otherwise, at)
    }

    // ── the operator ladder ───────────────────────────────────────────────
    //
    // NOTE: LANG EL `master05-expressions.adoc` §Precedence and Parentheses
    // makes the operator tables govern where `ElParser.g4` 3494da94 and
    // 767ce213 order the operators otherwise.

    fn parse_implies(&mut self) -> Result<B::Expr, ElError> {
        self.left_associative(&[Token::SymImplies], Self::parse_xor)
    }

    fn parse_xor(&mut self) -> Result<B::Expr, ElError> {
        self.left_associative(&[Token::SymXor], Self::parse_or)
    }

    fn parse_or(&mut self) -> Result<B::Expr, ElError> {
        self.left_associative(&[Token::SymOr], Self::parse_and)
    }

    fn parse_and(&mut self) -> Result<B::Expr, ElError> {
        self.left_associative(&[Token::SymAnd], Self::parse_not)
    }

    fn parse_not(&mut self) -> Result<B::Expr, ElError> {
        if self.peek_at(0) == Some(&Token::SymNot) {
            let at = self.at();
            self.pos += 1;
            let operand = self.nested(Self::parse_not)?;
            return self
                .builder
                .unary(operator_of(&Token::SymNot, at)?, operand, at);
        }
        self.parse_relational()
    }

    /// The Relational Operators table, "equal precedence": `elEqualityBinop`
    /// and `elComparisonBinop` on one left-associative level.
    fn parse_relational(&mut self) -> Result<B::Expr, ElError> {
        self.left_associative(
            &[
                Token::SymEq,
                Token::SymNe,
                Token::SymLt,
                Token::SymLe,
                Token::SymGt,
                Token::SymGe,
            ],
            Self::parse_additive,
        )
    }

    /// `elExprAddSub` over `elAddSubBinop`.
    fn parse_additive(&mut self) -> Result<B::Expr, ElError> {
        self.left_associative(
            &[Token::SymPlus, Token::SymMinus],
            Self::parse_multiplicative,
        )
    }

    /// `elExprMultDiv` over `elMultDivBinop`.
    fn parse_multiplicative(&mut self) -> Result<B::Expr, ElError> {
        self.left_associative(
            &[Token::SymStar, Token::SymSlash, Token::SymPercent],
            Self::parse_exponent,
        )
    }

    /// `elExprExp : elExprNot ( '^' elExprExp )?`, right-associative.
    fn parse_exponent(&mut self) -> Result<B::Expr, ElError> {
        let left = self.parse_terminal()?;
        if self.peek_at(0) != Some(&Token::SymCarat) {
            return Ok(left);
        }
        let at = self.at();
        self.pos += 1;
        let right = self.nested(Self::parse_exponent)?;
        self.builder
            .binary(operator_of(&Token::SymCarat, at)?, left, right, at)
    }

    /// One left-associative level: `operand ( op operand )*`.
    fn left_associative(
        &mut self,
        operators: &[Token],
        operand: fn(&mut Self) -> Result<B::Expr, ElError>,
    ) -> Result<B::Expr, ElError> {
        let mut left = operand(self)?;
        while let Some(token) = self.peek_at(0).filter(|t| operators.contains(t)).cloned() {
            let at = self.at();
            self.pos += 1;
            let right = operand(self)?;
            left = self
                .builder
                .binary(operator_of(&token, at)?, left, right, at)?;
        }
        Ok(left)
    }

    // ── terminals ─────────────────────────────────────────────────────────

    /// `elExprTerminal`: the void comparison, a parenthesised expression, an
    /// atom, a `matches` constraint, a quantifier, or a decision table.
    fn parse_terminal(&mut self) -> Result<B::Expr, ElError> {
        let at = self.at();
        match self.peek_at(0) {
            Some(Token::LParen) => {
                self.pos += 1;
                let inner = self.parse_expression()?;
                if self.peek_at(0) == Some(&Token::SymComma) {
                    return self.unsupported(
                        "a list literal (`PrimitiveValuesParser.g4` primitiveList) is not realised",
                    );
                }
                self.expect(&Token::RParen, "')'")?;
                Ok(inner)
            }
            Some(Token::SymForAll | Token::SymThereExists)
                if self.peek_at(1) != Some(&Token::LParen) =>
            {
                self.parse_quantifier_or_void_comparison()
            }
            Some(Token::SymCase | Token::SymWhen) => self.unsupported(
                "decision tables (`ElParser.g4` dlCaseTable, dlConditionTable) are not realised",
            ),
            Some(Token::LBracket | Token::LCurly | Token::SymIvlDelim) => self.unsupported(
                "a structured literal (`PrimitiveValuesParser.g4` primitiveStructure) is not realised",
            ),
            _ => {
                if let Some(literal) = self.literal()? {
                    return self.builder.literal(literal, at);
                }
                let generator = self.parse_value_generator()?;
                if self.peek_at(0) == Some(&Token::SymMatches) {
                    return self.parse_matches(generator);
                }
                Ok(generator)
            }
        }
    }

    /// `elSimpleTerminal`: a primitive literal or a value generator, each
    /// result of a ternary.
    fn parse_simple_terminal(&mut self) -> Result<B::Expr, ElError> {
        let at = self.at();
        if matches!(self.peek_at(0), Some(Token::Character(_))) {
            return self.err("`elSimpleTerminal` takes no character literal");
        }
        if matches!(
            self.peek_at(0),
            Some(Token::LBracket | Token::LCurly | Token::LParen | Token::SymIvlDelim)
        ) {
            return self.unsupported(
                "a structured literal (`PrimitiveValuesParser.g4` primitiveStructure) is not realised",
            );
        }
        if let Some(literal) = self.literal()? {
            return self.builder.literal(literal, at);
        }
        self.parse_value_generator()
    }

    /// `elExprMatches : elValueGenerator SYM_MATCHES '{'
    /// primitiveObjectMatcher '}'`, its right-hand side captured verbatim.
    fn parse_matches(&mut self, subject: B::Expr) -> Result<B::Expr, ElError> {
        let at = self.at();
        self.pos += 1;
        let (raw, raw_at) = self.constraint_rhs()?;
        let right = self.builder.constraint(&raw, raw_at)?;
        self.builder
            .binary(operator_of(&Token::SymMatches, at)?, subject, right, at)
    }

    /// `elExprForAll`, `elExprThereExists` and `elExprVoidComparison`: a
    /// quantifier binds `elVariableId ':'`; anything else after `∃` is the
    /// value generator of a void comparison.
    fn parse_quantifier_or_void_comparison(&mut self) -> Result<B::Expr, ElError> {
        let at = self.at();
        let universal = self.peek_at(0) == Some(&Token::SymForAll);
        self.pos += 1;
        let binding = self
            .lc_name(0)
            .filter(|_| self.peek_at(1) == Some(&Token::SymColon));
        let Some(variable) = binding else {
            if universal {
                return self.err("expected `variable :` after `for_all`");
            }
            let operand = self.parse_value_generator()?;
            return self.builder.attached(operand, at);
        };
        self.pos += 2;
        let collection = self.parse_value_generator()?;
        self.expect(
            &Token::SymBrokenBar,
            "'\u{00A6}' before the quantified condition",
        )?;
        let condition = self.parse_expression()?;
        self.builder
            .quantified(universal, &variable, collection, condition, at)
    }

    /// The literal at the cursor (`elAtom`'s primitive alternatives), consumed,
    /// or `None` when the cursor is not on one.
    fn literal(&mut self) -> Result<Option<ElLiteral>, ElError> {
        let negative = match self.peek_at(0) {
            Some(Token::SymMinus) => Some(true),
            Some(Token::SymPlus) => Some(false),
            _ => None,
        };
        if let Some(negative) = negative {
            // `integerValue`, `realValue` and `durationValue` take one
            // leading sign; no other operand does.
            let signed = match self.peek_at(1) {
                Some(
                    Token::Integer(text)
                    | Token::Real(text)
                    | Token::RealPercent(text)
                    | Token::PowerOfTen(text),
                ) => number(text, negative).map_err(|message| self.parse_err(message))?,
                Some(Token::Iso8601Duration(text)) => {
                    let magnitude = text.trim_start_matches('-');
                    let flips = negative != text.starts_with('-');
                    ElLiteral::Duration(if flips {
                        format!("-{magnitude}")
                    } else {
                        magnitude.to_owned()
                    })
                }
                _ => return self.err("a sign applies only to a number or a duration"),
            };
            self.pos += 2;
            return Ok(Some(signed));
        }
        let literal = match self.peek_at(0) {
            Some(Token::SymTrue) => ElLiteral::Boolean(true),
            Some(Token::SymFalse) => ElLiteral::Boolean(false),
            Some(
                Token::Integer(text)
                | Token::Real(text)
                | Token::RealPercent(text)
                | Token::PowerOfTen(text),
            ) => number(text, false).map_err(|message| self.parse_err(message))?,
            Some(Token::String(text)) => {
                ElLiteral::String(decode_string(text).map_err(|message| self.parse_err(message))?)
            }
            Some(Token::StringLit(text)) => ElLiteral::String(
                text.get(3..text.len().saturating_sub(3))
                    .unwrap_or_default()
                    .to_owned(),
            ),
            Some(Token::Character(text)) => {
                ElLiteral::Character(decode_char(text).map_err(|message| self.parse_err(message))?)
            }
            Some(Token::Iso8601Date(text)) => ElLiteral::Date(text.clone()),
            Some(Token::Iso8601Time(text)) => ElLiteral::Time(text.clone()),
            Some(Token::Iso8601DateTime(text)) => ElLiteral::DateTime(text.clone()),
            Some(Token::Iso8601Duration(text)) => ElLiteral::Duration(text.clone()),
            Some(
                Token::TermCodeRef(text)
                | Token::LocalTermCodeRef(text)
                | Token::LocalTermCodeId(text)
                | Token::QualifiedTermCodeId(text),
            ) => ElLiteral::TermCode(text.clone()),
            _ => return Ok(None),
        };
        self.pos += 1;
        Ok(Some(literal))
    }

    // ── value generators ──────────────────────────────────────────────────

    /// `elValueGenerator : SYM_SELF | elBareRef | elScopedFeatureRef`, with
    /// `elScoper : ( typeId '.' )? ( elBareRef '.' )+`.
    fn parse_value_generator(&mut self) -> Result<B::Expr, ElError> {
        let at = self.at();
        if self.eat(&Token::SymSelf) {
            return self.builder.self_ref(at);
        }
        let mut current = if let Some(type_id) = self.type_scoper()? {
            let scoper = self.builder.type_ref(&type_id, at)?;
            let first = self.parse_bare_ref(Some(scoper))?;
            self.expect(
                &Token::SymDot,
                "'.' and a feature: a type scoper qualifies at least two references",
            )?;
            self.parse_bare_ref(Some(first))?
        } else {
            self.parse_bare_ref(None)?
        };
        while self.eat(&Token::SymDot) {
            current = self.parse_bare_ref(Some(current))?;
        }
        Ok(current)
    }

    /// A `typeId '.'` scoper at the cursor, consumed with its `.`, or `None`
    /// with the cursor untouched.
    ///
    /// NOTE: `ElParser.g4` cannot tell a plain `UC_ID` type scoper from an
    /// `elConstantId` scoper (the TODO on its `elValueGenerator`); a plain
    /// name reads as the constant, a generic or value-constrained one as a type.
    fn type_scoper(&mut self) -> Result<Option<String>, ElError> {
        if !matches!(self.peek_at(0), Some(Token::AlphaUcId(_)))
            || !matches!(
                self.peek_at(1),
                Some(Token::SymLt | Token::SymLeftGuillemet)
            )
        {
            return Ok(None);
        }
        let start = self.pos;
        match self.nested(Self::parse_type_id) {
            Ok(type_id) if self.eat(&Token::SymDot) => Ok(Some(type_id)),
            Ok(_) | Err(ElError::Parse { .. }) => {
                self.pos = start;
                Ok(None)
            }
            Err(other) => Err(other),
        }
    }

    /// `typeId : simpleTypeId | genericTypeId`, rendered back to its text
    /// (`List<Real>`, `String«org.example.codes»`).
    fn parse_type_id(&mut self) -> Result<String, ElError> {
        let Some(Token::AlphaUcId(name)) = self.peek_at(0).cloned() else {
            return self.err("expected a type name");
        };
        self.pos += 1;
        if self.eat(&Token::SymLt) {
            let mut parameters = vec![self.nested(Self::parse_type_id)?];
            while self.eat(&Token::SymComma) {
                parameters.push(self.nested(Self::parse_type_id)?);
            }
            self.expect(&Token::SymGt, "'>' closing the generic type parameters")?;
            return Ok(format!("{name}<{}>", parameters.join(",")));
        }
        if self.peek_at(0) == Some(&Token::SymLeftGuillemet) {
            let namespace = self.namespace_id()?;
            return Ok(format!("{name}\u{00AB}{namespace}\u{00BB}"));
        }
        Ok(name)
    }

    /// `typeValueConstraint : '«' namespaceId '»'`, with `namespaceId :
    /// namespaceSegmentId ( '.' namespaceSegmentId )+` and `namespaceSegmentId
    /// : LC_ID | UC_ID | WEB_ID`, read from the source between the guillemets.
    fn namespace_id(&mut self) -> Result<String, ElError> {
        let open_end = self.toks.get(self.pos).map_or(0, |t| t.span.end);
        self.pos += 1;
        let close = self
            .toks
            .get(self.pos..)
            .unwrap_or_default()
            .iter()
            .position(|t| t.token == Token::SymRightGuillemet);
        let Some(close) = close else {
            return self.err("expected '\u{00BB}' closing a type value constraint");
        };
        let close_start = self
            .toks
            .get(self.pos + close)
            .map_or(open_end, |t| t.span.start);
        let text = self.src.get(open_end..close_start).unwrap_or_default();
        let segments: Vec<&str> = text.split('.').collect();
        let well_formed = segments.len() >= 2
            && segments.iter().all(|segment| {
                !segment.is_empty()
                    && segment
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                    && !segment.starts_with('-')
            });
        if !well_formed {
            return self
                .err("a type value constraint names a dotted namespace of at least two segments");
        }
        self.pos += close + 1;
        Ok(text.to_owned())
    }

    /// `elBareRef : elInstantiableRef | elFunctionCall | elConstantId`, in the
    /// scope of `scoper` when there is one.
    fn parse_bare_ref(&mut self, scoper: Option<B::Expr>) -> Result<B::Expr, ElError> {
        let at = self.at();
        match self.peek_at(0).cloned() {
            Some(Token::SymResult) if scoper.is_none() => {
                self.pos += 1;
                return self.builder.result_ref(at);
            }
            Some(Token::VariableId(name)) if scoper.is_none() => {
                self.pos += 1;
                return self
                    .builder
                    .bound_variable(name.trim_start_matches('$'), at);
            }
            Some(Token::AlphaUcId(name)) => {
                self.pos += 1;
                return self.builder.feature_ref(scoper, &name, None, at);
            }
            _ => {}
        }
        let Some(name) = self.lc_name(0) else {
            return self.err("expected a feature name");
        };
        self.pos += 1;
        // `elFunctionCall : elLcId '(' elArgsList? ')'`; a bare `elLcId` is
        // an `elVariableId`.
        let args = if self.eat(&Token::LParen) {
            let mut list = Vec::new();
            if self.peek_at(0) != Some(&Token::RParen) {
                loop {
                    list.push(self.parse_expression()?);
                    if !self.eat(&Token::SymComma) {
                        break;
                    }
                }
            }
            self.expect(&Token::RParen, "')' closing an argument list")?;
            Some(list)
        } else {
            None
        };
        self.builder.feature_ref(scoper, &name, args, at)
    }

    /// The `elLcId` `ahead` tokens past the cursor: an `LC_ID`, or one of
    /// the keywords `ElParser.g4` admits as routine names (`for_all`,
    /// `there_exists`, `matches`, `assert`), spelled as written.
    fn lc_name(&self, ahead: usize) -> Option<String> {
        let entry = self.toks.get(self.pos + ahead)?;
        match &entry.token {
            Token::AlphaLcId(name) => Some(name.clone()),
            Token::SymForAll | Token::SymThereExists | Token::SymMatches | Token::SymAssert => {
                let text = self.src.get(entry.span.clone())?;
                text.starts_with(|c: char| c.is_ascii_lowercase())
                    .then(|| text.to_owned())
            }
            _ => None,
        }
    }

    /// Captures the verbatim `{ … }` source of a `matches` right-hand side by
    /// brace depth, or the single `CONTAINED_REGEXP` token.
    fn constraint_rhs(&mut self) -> Result<(String, usize), ElError> {
        if let Some(Token::ContainedRegexp(raw)) = self.peek_at(0).cloned() {
            let at = self.at();
            self.pos += 1;
            return Ok((raw, at));
        }
        let Some(open) = self.toks.get(self.pos) else {
            return self.err("expected '{' or a regex after 'matches'");
        };
        if open.token != Token::LCurly {
            return self.err("expected '{' or a regex after 'matches'");
        }
        let start = open.span.start;
        let mut depth = 0usize;
        while let Some(entry) = self.toks.get(self.pos) {
            let end = entry.span.end;
            if entry.token == Token::LCurly {
                depth += 1;
            } else if entry.token == Token::RCurly {
                depth = depth.saturating_sub(1);
            }
            self.pos += 1;
            if depth == 0 {
                let Some(raw) = self.src.get(start..end) else {
                    return self.err("a constraint's token spans do not slice the source");
                };
                return Ok((raw.to_owned(), start));
            }
        }
        self.err("unterminated '{ … }' constraint after 'matches'")
    }
}

/// Whether `token`, right after a closing `]`, `)` or `}`, continues an
/// operator expression.
fn continues_an_operator_expression(token: &Token) -> bool {
    matches!(
        token,
        Token::SymImplies
            | Token::SymXor
            | Token::SymOr
            | Token::SymAnd
            | Token::SymEq
            | Token::SymNe
            | Token::SymLt
            | Token::SymLe
            | Token::SymGt
            | Token::SymGe
            | Token::SymPlus
            | Token::SymMinus
            | Token::SymStar
            | Token::SymSlash
            | Token::SymPercent
            | Token::SymCarat
            | Token::SymInterrogation
            | Token::SymMatches
    )
}

/// The [`ElOperator`] of a token the caller has already matched.
fn operator_of(token: &Token, at: usize) -> Result<ElOperator, ElError> {
    ElOperator::of(token).ok_or_else(|| ElError::Parse {
        at,
        message: format!("{token:?} is not an EL operator"),
    })
}

/// The numeric literal a number token spells, negated when `negative`.
///
/// `PrimitiveTypesLexer.g4`: `INTEGER` and `SCI_INTEGER` (an `E` or `x 10^`
/// exponent) are integers; `REAL`, `SCI_REAL` and `REAL_PERCENT` are reals.
fn number(text: &str, negative: bool) -> Result<ElLiteral, String> {
    let sign: i8 = if negative { -1 } else { 1 };
    if let Some(percent) = text.strip_suffix('%') {
        // NOTE: LANG EL `master04-terminal_entities.adoc` §Literals lists
        // `22.5%` as a `Real`; it reads here as the fraction it denotes.
        let value = percent
            .parse::<f64>()
            .map_err(|e| format!("invalid percentage {text:?}: {e}"))?;
        return Ok(ElLiteral::Real(f64::from(sign) * value / 100.0));
    }
    let (mantissa, exponent) = split_exponent(text)?;
    if mantissa.contains('.') {
        let value = format!("{mantissa}e{exponent}")
            .parse::<f64>()
            .map_err(|e| format!("invalid real {text:?}: {e}"))?;
        return Ok(ElLiteral::Real(f64::from(sign) * value));
    }
    let base = mantissa
        .parse::<i64>()
        .map_err(|e| format!("invalid integer {text:?}: {e}"))?;
    // NOTE: `SCI_INTEGER` admits a negative exponent, which names no integer;
    // it is refused rather than rounded.
    let scale = u32::try_from(exponent)
        .ok()
        .and_then(|power| 10i64.checked_pow(power))
        .ok_or_else(|| format!("{text:?} is not an integer value in range"))?;
    base.checked_mul(scale)
        .and_then(|value| value.checked_mul(i64::from(sign)))
        .map(ElLiteral::Integer)
        .ok_or_else(|| format!("integer {text:?} is out of range"))
}

/// Splits a number into its mantissa and its `E` or `x 10^` exponent.
fn split_exponent(text: &str) -> Result<(&str, i64), String> {
    let (mantissa, power) = if let Some((mantissa, power)) = text.split_once('x') {
        let power = power.trim_start().strip_prefix("10").unwrap_or(power);
        let power = power.trim_start().strip_prefix('^').unwrap_or(power);
        (mantissa.trim_end(), power.trim())
    } else if let Some((mantissa, power)) = text.split_once(['e', 'E']) {
        (mantissa, power)
    } else {
        return Ok((text, 0));
    };
    let exponent = power
        .parse::<i64>()
        .map_err(|e| format!("invalid exponent in {text:?}: {e}"))?;
    Ok((mantissa, exponent))
}

/// Decodes a double-quoted EL string literal (strip delimiters, decode the
/// `master03` escapes).
fn decode_string(raw: &str) -> Result<String, String> {
    crate::v1_1::escape::decode_string_literal(raw)
        .map_err(|e| format!("invalid string literal {raw:?}: {e}"))
}

/// Decodes a single-quoted character literal to its one `char`.
fn decode_char(raw: &str) -> Result<char, String> {
    let text = crate::v1_1::escape::decode_character_literal(raw)
        .map_err(|e| format!("invalid character literal {raw:?}: {e}"))?;
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(only), None) => Ok(only),
        _ => Err(format!("{raw:?} is not one character")),
    }
}
