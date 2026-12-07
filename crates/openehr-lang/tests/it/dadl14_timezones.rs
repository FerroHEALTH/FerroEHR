// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: Apache-2.0

//! The ADL 1.4 dADL time zones of SPECPR-184 (`AM/docs/ADL1.4/master04-dadl.adoc`
//! §Dates and Times: `Z`, `±hh:mm`, `±hhmm` or `±hh`, the forms of BASE
//! `Iso8601_timezone`) read as one value in the dADL reading only; the ODIN,
//! ADL and BEL readings, whose grammars keep `±hhmm`, lex as before.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "integration-test assertions and fixture plumbing"
)]

use openehr_lang::v1_1::lexer::{Language, Token, lex, lex_adl14_dadl};
use openehr_lang::v1_1::odin::{OdinValue, parse, parse_adl14_dadl};

fn tokens(read: &[openehr_lang::v1_1::lexer::Spanned]) -> Vec<(Token, std::ops::Range<usize>)> {
    read.iter()
        .map(|s| (s.token.clone(), s.span.clone()))
        .collect()
}

#[test]
fn every_zone_form_reads_as_one_time_or_date_time_in_dadl() {
    for time in [
        "10:15:30Z",
        "10:15:30+01:00",
        "10:15:30-05:30",
        "10:15:30+0100",
        "10:15:30+01",
        "10:15:30,5-05",
        "10:15:30.25+01:00",
    ] {
        let read = lex_adl14_dadl(time).expect("the dADL time lexes");
        assert_eq!(
            tokens(&read),
            [(Token::Iso8601Time(time.to_owned()), 0..time.len())]
        );
    }
    for date_time in [
        "2026-12-07T10:15:30Z",
        "2026-12-07T10:15:30+01:00",
        "2026-12-07T10:15:30-0530",
        "2026-12-07T10:15:30+01",
        "2026-12-07T10:15:30,5-05:30",
    ] {
        let read = lex_adl14_dadl(date_time).expect("the dADL date/time lexes");
        assert_eq!(
            tokens(&read),
            [(
                Token::Iso8601DateTime(date_time.to_owned()),
                0..date_time.len()
            )]
        );
    }
}

#[test]
fn dadl_values_parse_with_their_zone() {
    let value = parse_adl14_dadl("t = <10:15:30+01:00>\nd = <2026-12-07T10:15:30-05>")
        .expect("the dADL document parses");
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
}

/// The token streams the ODIN, ADL and BEL readings produced for these inputs
/// before SPECPR-184 was adopted, which they must keep.
#[test]
fn the_other_readings_lex_the_widened_zones_as_before() {
    let split_time = vec![
        (Token::Iso8601Time("10:00:00".to_owned()), 0..8),
        (Token::SymPlus, 8..9),
        (Token::Iso8601Time("01:00".to_owned()), 9..14),
    ];
    let split_hours = vec![
        (Token::Iso8601Time("10:00:00".to_owned()), 0..8),
        (Token::SymPlus, 8..9),
        (Token::Integer("01".to_owned()), 9..11),
    ];
    let split_date_time = vec![
        (
            Token::Iso8601DateTime("2026-12-07T10:00:00".to_owned()),
            0..19,
        ),
        (Token::SymMinus, 19..20),
        (Token::Iso8601Time("05:30".to_owned()), 20..25),
    ];
    for language in [Language::Odin, Language::Adl, Language::Bel] {
        let read = |src: &str| tokens(&lex(language, src).expect("lexes as before"));
        assert_eq!(read("10:00:00+01:00"), split_time, "{language:?}");
        assert_eq!(read("10:00:00+01"), split_hours, "{language:?}");
        assert_eq!(
            read("2026-12-07T10:00:00-05:30"),
            split_date_time,
            "{language:?}"
        );
        assert_eq!(
            read("10:00:00+0100"),
            [(Token::Iso8601Time("10:00:00+0100".to_owned()), 0..13)],
            "{language:?}"
        );
    }
}

#[test]
fn odin_still_refuses_the_dadl_only_zones() {
    assert!(parse("t = <10:15:30+01:00>").is_err());
    assert!(parse("d = <2026-12-07T10:15:30+01>").is_err());
    assert!(parse("t = <10:15:30+0100>").is_ok());
}
