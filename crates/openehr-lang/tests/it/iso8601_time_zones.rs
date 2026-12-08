// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: Apache-2.0

//! The ISO 8601 time zones of `base_lexer.g4` `TIMEZONE` since SPECPR-184
//! (`'Z' | ('+'|'-') TZ_HOUR ( ':'? MINUTE )?`: `Z`, `±hh:mm`, `±hhmm` or
//! `±hh`) read as one value in the ADL, ODIN and BEL readings; the EL reading,
//! whose `PrimitiveTypesLexer.g4` `TIMEZONE` keeps `±hhmm`, lexes as before.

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
    for language in [Language::Odin, Language::Adl, Language::Bel] {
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

/// The EL reading keeps the token streams it produced before SPECPR-184
/// reached `base_lexer.g4`: its own grammar admits only `±hhmm`.
#[test]
fn the_el_reading_lexes_the_wider_zones_as_before() {
    let read = |src: &str| tokens(&lex(Language::El, src).expect("lexes as before"));
    assert_eq!(
        read("10:00:00+01:00"),
        [
            (Token::Iso8601Time("10:00:00".to_owned()), 0..8),
            (Token::SymPlus, 8..9),
            (Token::Iso8601Time("01:00".to_owned()), 9..14),
        ]
    );
    assert_eq!(
        read("10:00:00+01"),
        [
            (Token::Iso8601Time("10:00:00".to_owned()), 0..8),
            (Token::SymPlus, 8..9),
            (Token::Integer("01".to_owned()), 9..11),
        ]
    );
    assert_eq!(
        read("2026-12-07T10:00:00-05:30"),
        [
            (
                Token::Iso8601DateTime("2026-12-07T10:00:00".to_owned()),
                0..19,
            ),
            (Token::SymMinus, 19..20),
            (Token::Iso8601Time("05:30".to_owned()), 20..25),
        ]
    );
    assert_eq!(
        read("10:00:00+0100"),
        [(Token::Iso8601Time("10:00:00+0100".to_owned()), 0..13)]
    );
}
