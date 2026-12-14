// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The ISO 8601 time zones of `base_lexer.g4` `TIMEZONE` since SPECPR-184
//! (`'Z' | ('+'|'-') TZ_HOUR ( ':'? MINUTE )?`: `Z`, `±hh:mm`, `±hhmm` or
//! `±hh`) read as one value in every reading. EL's `PrimitiveTypesLexer.g4`
//! `TIMEZONE` writes only `±hhmm`, and EL takes the ISO 8601 extended `±hh:mm`
//! beside it, so a date-time with a numeric offset is one literal.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test assertions and fixture plumbing"
)]

use openehr_lang::v1_1::lexer::{Language, Token, lex};
use openehr_lang::v1_1::odin::{OdinValue, parse};

fn tokens(read: &[openehr_lang::v1_1::lexer::Spanned]) -> Vec<(Token, std::ops::Range<usize>)> {
    read.iter()
        .map(|s| (s.token.clone(), s.span.clone()))
        .collect()
}

#[test]
fn every_zone_form_reads_as_one_time_or_date_time() {
    for language in [Language::Odin, Language::Adl, Language::Bel, Language::El] {
        for time in [
            "10:15:30Z",
            "10:15:30+01:00",
            "10:15:30-05:30",
            "10:15:30+0100",
            "10:15:30+01",
            "10:15:30,5-05",
            "10:15:30.25+01:00",
            "10:15+01:00",
        ] {
            let read = lex(language, time).expect("the time lexes");
            assert_eq!(
                tokens(&read),
                [(Token::Iso8601Time(time.to_owned()), 0..time.len())],
                "{language:?}"
            );
        }
        for date_time in [
            "2026-12-07T10:15:30Z",
            "2026-12-07T10:15:30+01:00",
            "2026-12-07T10:15:30-0530",
            "2026-12-07T10:15:30+01",
            "2026-12-07T10:15:30,5-05:30",
            "2026-12-07T10:15-05",
        ] {
            let read = lex(language, date_time).expect("the date/time lexes");
            assert_eq!(
                tokens(&read),
                [(
                    Token::Iso8601DateTime(date_time.to_owned()),
                    0..date_time.len()
                )],
                "{language:?}"
            );
        }
    }
}

#[test]
fn odin_values_parse_with_their_zone() {
    let value = parse("t = <10:15:30+01:00>\nd = <2026-12-07T10:15:30-05>\nc = <10:15:30+0100>")
        .expect("the ODIN document parses");
    let OdinValue::Object(fields) = value else {
        panic!("expected an object");
    };
    assert_eq!(
        fields.get("t"),
        Some(&OdinValue::Time("10:15:30+01:00".to_owned()))
    );
    assert_eq!(
        fields.get("d"),
        Some(&OdinValue::DateTime("2026-12-07T10:15:30-05".to_owned()))
    );
    assert_eq!(
        fields.get("c"),
        Some(&OdinValue::Time("10:15:30+0100".to_owned()))
    );
}

/// A date-time literal with a numeric offset is one EL token, whatever
/// follows it, so a comparison keeps both operands whole.
#[test]
fn el_reads_a_numeric_offset_as_part_of_its_literal() {
    let read = |src: &str| tokens(&lex(Language::El, src).expect("the EL text lexes"));
    for date_time in [
        "2026-03-28T12:00:00Z",
        "2026-03-28T12:00:00+01:00",
        "2026-03-28T12:00:00-05:30",
        "2026-03-28T12:00:00+0100",
        "2026-03-28T12:00:00-0530",
        "2026-03-28T12:00:00.250+01:00",
        "2026-03-28T12:00:00,5-05:30",
        "2026-03-28T12:00:00.250+0100",
    ] {
        assert_eq!(
            read(date_time),
            [(
                Token::Iso8601DateTime(date_time.to_owned()),
                0..date_time.len()
            )]
        );
    }
    for time in [
        "12:00:00Z",
        "12:00:00+01:00",
        "12:00:00-05:30",
        "12:00:00.5+0100",
    ] {
        assert_eq!(
            read(time),
            [(Token::Iso8601Time(time.to_owned()), 0..time.len())]
        );
    }
    assert_eq!(
        read("2026-03-28T12:00:00+01:00 < 2026-03-28T12:00:00Z"),
        [
            (
                Token::Iso8601DateTime("2026-03-28T12:00:00+01:00".to_owned()),
                0..25,
            ),
            (Token::SymLt, 26..27),
            (
                Token::Iso8601DateTime("2026-03-28T12:00:00Z".to_owned()),
                28..48,
            ),
        ]
    );
}
