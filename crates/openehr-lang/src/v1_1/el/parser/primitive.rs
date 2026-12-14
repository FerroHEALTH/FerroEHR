// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The primitive objects (`PrimitiveValuesParser.g4`) and the `matches`
//! value ranges (`Cadl2PrimitiveConstraintsParser.g4`) of the EL parser.

use crate::nesting::Nested;
use crate::v1_1::el::parser::Parser;
use crate::v1_1::el::{ElBound, ElBuilder, ElError, ElInterval, ElLiteral, ElMatcher, ElPrimitive};
use crate::v1_1::lexer::Token;

impl<B: ElBuilder> Parser<'_, '_, B> {
    // ── primitive objects (`PrimitiveValuesParser.g4`) ────────────────────

    /// `primitiveObject : primitiveStructure | primitiveValue`.
    pub(super) fn primitive_object(&mut self) -> Result<ElPrimitive, ElError> {
        if matches!(
            self.peek_at(0),
            Some(Token::LBracket | Token::LCurly | Token::LParen | Token::SymIvlDelim)
        ) {
            return self.nested(Self::primitive_structure);
        }
        match self.literal()? {
            Some(value) => Ok(ElPrimitive::Value(value)),
            None => self.err("expected a primitive value or structure"),
        }
    }

    /// `primitiveStructure`: a list, array, set, map or interval.
    pub(super) fn primitive_structure(&mut self) -> Result<ElPrimitive, ElError> {
        match self.peek_at(0) {
            Some(Token::LParen) => self.primitive_list(),
            Some(Token::LBracket) => {
                self.pos += 1;
                let values = self.primitive_values(&Token::RBracket)?;
                self.expect(&Token::RBracket, "']' closing an array")?;
                Ok(ElPrimitive::Array(values))
            }
            Some(Token::LCurly) if self.peek_at(1) == Some(&Token::LBracket) => {
                self.primitive_map()
            }
            Some(Token::LCurly) => {
                self.pos += 1;
                let values = self.primitive_values(&Token::RCurly)?;
                self.expect(&Token::RCurly, "'}' closing a set")?;
                Ok(ElPrimitive::Set(values))
            }
            Some(Token::SymIvlDelim) => Ok(ElPrimitive::Interval(self.interval()?)),
            _ => self.err("expected a list, array, set, map or interval"),
        }
    }

    /// `primitiveList : '(' primitiveValues? ')'`, which an `elExprTerminal`
    /// reads only when it is empty or holds two or more values.
    pub(super) fn primitive_list(&mut self) -> Result<ElPrimitive, ElError> {
        self.expect(&Token::LParen, "'('")?;
        let values = self.primitive_values(&Token::RParen)?;
        self.expect(&Token::RParen, "')' closing a list")?;
        if values.len() == 1 {
            return self.err("a parenthesised single value is an expression, not a list");
        }
        Ok(ElPrimitive::List(values))
    }

    /// `primitiveMap : '{' '[' primitiveMapEntry ( ',' primitiveMapEntry )*
    /// ']' '}'`, with `primitiveMapEntry : primitiveMapKey ':'
    /// primitiveObject`.
    fn primitive_map(&mut self) -> Result<ElPrimitive, ElError> {
        self.pos += 2;
        let mut entries = Vec::new();
        loop {
            let Some(key @ (ElLiteral::String(_) | ElLiteral::Integer(_) | ElLiteral::Real(_))) =
                self.literal()?
            else {
                return self.err("a map key is a string, integer or real value");
            };
            self.expect(&Token::SymColon, "':' after a map key")?;
            let value = self.primitive_object()?;
            entries.push((key, value));
            if !self.eat(&Token::SymComma) {
                break;
            }
        }
        self.expect(&Token::RBracket, "']' closing the map entries")?;
        self.expect(&Token::RCurly, "'}' closing a map")?;
        Ok(ElPrimitive::Map(entries))
    }

    /// `primitiveValues`: one or more values of one kind, separated by `,`,
    /// or none when `close` follows at once.
    fn primitive_values(&mut self, close: &Token) -> Result<Vec<ElLiteral>, ElError> {
        if self.peek_at(0) == Some(close) {
            return Ok(Vec::new());
        }
        let mut values = Vec::new();
        loop {
            let Some(value) = self.literal()? else {
                return self.err("expected a primitive value");
            };
            if values
                .first()
                .is_some_and(|first| !same_kind(first, &value))
            {
                return self.err("the values of a list, array or set are of one type");
            }
            values.push(value);
            if !self.eat(&Token::SymComma) {
                return Ok(values);
            }
        }
    }

    /// `*Interval : '|' *IntervalRange '|'`, with the range forms `SYM_GT? v
    /// '..' SYM_LT? v`, `relop? v` and `v SYM_PLUS_OR_MINUS m`.
    fn interval(&mut self) -> Result<ElInterval, ElError> {
        self.expect(&Token::SymIvlDelim, "'|' opening an interval")?;
        let relop = self
            .peek_at(0)
            .filter(|t| matches!(t, Token::SymLt | Token::SymLe | Token::SymGt | Token::SymGe))
            .cloned();
        if relop.is_some() {
            self.pos += 1;
        }
        let first = self.interval_value()?;
        let interval = if self.eat(&Token::SymIvlSep) {
            if !matches!(relop, None | Some(Token::SymGt)) {
                return self.err("a two-sided interval opens with at most '>'");
            }
            let upper_excluded = self.eat(&Token::SymLt);
            let second = self.interval_value()?;
            if !same_kind(&first, &second) {
                return self.err("both bounds of an interval are of one type");
            }
            ElInterval::Bounded {
                lower: Some(ElBound {
                    value: first,
                    included: relop.is_none(),
                }),
                upper: Some(ElBound {
                    value: second,
                    included: !upper_excluded,
                }),
            }
        } else if self.eat(&Token::SymPlusOrMinus) {
            if relop.is_some() {
                return self.err("a '+/-' interval takes no relational prefix");
            }
            let margin = self.interval_value()?;
            let temporal = matches!(
                first,
                ElLiteral::Date(_) | ElLiteral::Time(_) | ElLiteral::DateTime(_)
            );
            let fits = if temporal {
                matches!(margin, ElLiteral::Duration(_))
            } else {
                same_kind(&first, &margin)
            };
            if !fits {
                return self.err("a '+/-' margin is of the centre's type, or a duration");
            }
            ElInterval::Tolerance {
                centre: first,
                margin,
            }
        } else {
            let bound = |included| ElBound {
                value: first.clone(),
                included,
            };
            match relop {
                None => ElInterval::Bounded {
                    lower: Some(bound(true)),
                    upper: Some(bound(true)),
                },
                Some(Token::SymLt) => ElInterval::Bounded {
                    lower: None,
                    upper: Some(bound(false)),
                },
                Some(Token::SymLe) => ElInterval::Bounded {
                    lower: None,
                    upper: Some(bound(true)),
                },
                Some(Token::SymGt) => ElInterval::Bounded {
                    lower: Some(bound(false)),
                    upper: None,
                },
                Some(_) => ElInterval::Bounded {
                    lower: Some(bound(true)),
                    upper: None,
                },
            }
        };
        self.expect(&Token::SymIvlDelim, "'|' closing an interval")?;
        Ok(interval)
    }

    /// An interval bound: an integer, real, date, time, date-time or duration.
    fn interval_value(&mut self) -> Result<ElLiteral, ElError> {
        match self.literal()? {
            Some(
                value @ (ElLiteral::Integer(_)
                | ElLiteral::Real(_)
                | ElLiteral::Date(_)
                | ElLiteral::Time(_)
                | ElLiteral::DateTime(_)
                | ElLiteral::Duration(_)),
            ) => Ok(value),
            _ => self.err("an interval bound is a number, a date, a time or a duration"),
        }
    }

    // ── `matches` ─────────────────────────────────────────────────────────

    /// `elExprMatches : elValueGenerator SYM_MATCHES '{'
    /// primitiveObjectMatcher '}'`.
    pub(super) fn parse_matches(&mut self, subject: B::Expr) -> Result<B::Expr, ElError> {
        let at = self.at();
        self.pos += 1;
        let matcher = self.matcher()?;
        self.builder.matches(subject, matcher, at)
    }

    /// `'{' primitiveObjectMatcher '}'`: values, intervals, a constraint
    /// pattern, or a delimited regular expression.
    fn matcher(&mut self) -> Result<ElMatcher, ElError> {
        if let Some(Token::ContainedRegexp(raw)) = self.peek_at(0).cloned() {
            let regex = contained_regex(&raw).map_err(|message| self.parse_err(message))?;
            self.pos += 1;
            return Ok(ElMatcher::Regex(regex));
        }
        self.expect(&Token::LCurly, "'{' opening the value range of 'matches'")?;
        let matcher = if let Some(pattern) = self.constraint_pattern() {
            let range = if pattern.starts_with(['P', 'p']) && self.eat(&Token::SymSlash) {
                Some(if self.peek_at(0) == Some(&Token::SymIvlDelim) {
                    self.interval()?
                } else {
                    let value = self.interval_value()?;
                    if !matches!(value, ElLiteral::Duration(_)) {
                        return self.err("a duration pattern's range is a duration");
                    }
                    ElInterval::Bounded {
                        lower: Some(ElBound {
                            value: value.clone(),
                            included: true,
                        }),
                        upper: Some(ElBound {
                            value,
                            included: true,
                        }),
                    }
                })
            } else {
                None
            };
            ElMatcher::Pattern { pattern, range }
        } else if self.peek_at(0) == Some(&Token::SymIvlDelim) {
            let mut intervals = vec![self.interval()?];
            while self.eat(&Token::SymComma) {
                let next = self.interval()?;
                if !same_interval_kind(&intervals, &next) {
                    return self.err("the intervals of a matcher are of one type");
                }
                intervals.push(next);
            }
            ElMatcher::Intervals(intervals)
        } else {
            let values = self.primitive_values(&Token::RCurly)?;
            if values.is_empty() {
                return self.err("a matcher names at least one value");
            }
            if matches!(values.first(), Some(ElLiteral::Character(_))) {
                return self.err("`primitiveObjectMatcher` has no character matcher");
            }
            ElMatcher::Values(values)
        };
        self.expect(&Token::RCurly, "'}' closing the value range of 'matches'")?;
        Ok(matcher)
    }

    /// The `DATE_CONSTRAINT_PATTERN`, `TIME_CONSTRAINT_PATTERN`,
    /// `DATE_TIME_CONSTRAINT_PATTERN` or `DURATION_CONSTRAINT_PATTERN` at the
    /// cursor, consumed, or `None` with the cursor untouched.
    ///
    /// The EL reading lexes a pattern as the identifiers and symbols it is
    /// spelled with (`yyyy` `-` `mm`), so the cADL reading of the source from
    /// the cursor decides, and the EL tokens it spans are skipped.
    fn constraint_pattern(&mut self) -> Option<String> {
        let start = self.toks.get(self.pos)?.span.start;
        let rest = self.src.get(start..)?;
        let first = crate::v1_1::lexer::lex(crate::v1_1::lexer::Language::Adl, rest)
            .ok()?
            .into_iter()
            .next()?;
        let (Token::DateConstraintPattern(pattern)
        | Token::TimeConstraintPattern(pattern)
        | Token::DateTimeConstraintPattern(pattern)
        | Token::DurationConstraintPattern(pattern)) = first.token
        else {
            return None;
        };
        let end = start + first.span.end;
        while self.toks.get(self.pos).is_some_and(|t| t.span.start < end) {
            self.pos += 1;
        }
        Some(pattern)
    }
}

/// Whether two literals are of the same `primitiveValues` kind.
fn same_kind(left: &ElLiteral, right: &ElLiteral) -> bool {
    std::mem::discriminant(left) == std::mem::discriminant(right)
}

/// Whether `next` bounds the same kind of value as the intervals before it.
fn same_interval_kind(intervals: &[ElInterval], next: &ElInterval) -> bool {
    let kind = |interval: &ElInterval| match interval {
        ElInterval::Bounded { lower, upper } => lower
            .as_ref()
            .or(upper.as_ref())
            .map(|bound| std::mem::discriminant(&bound.value)),
        ElInterval::Tolerance { centre, .. } => Some(std::mem::discriminant(centre)),
    };
    intervals
        .first()
        .is_none_or(|first| kind(first) == kind(next))
}

/// The `DELIMITED_REGEX` inside a contained regexp `{ /re/ }` or
/// `{ ^re^ }`, with its delimiters.
///
/// A `; "assumed"` value makes it a `cString`, which
/// `primitiveObjectMatcher` does not reach.
fn contained_regex(raw: &str) -> Result<String, String> {
    let inner = raw
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .map(str::trim)
        .unwrap_or_default();
    let delimiter = inner.chars().next().unwrap_or_default();
    let closes = inner.len() >= 2 && inner.ends_with(delimiter);
    if !closes || !matches!(delimiter, '/' | '^') {
        return Err(format!(
            "{raw:?} is no delimited regular expression (an assumed value belongs to a cADL constraint)"
        ));
    }
    Ok(inner.to_owned())
}
