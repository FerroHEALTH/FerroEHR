// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The zone and the numbers of a date, time or date-time pattern (AM
//! `ADL2/master04.5-cadl_primitive_types.adoc` and `ADL1.4/master05-cadl.adoc`, the patterns and
//! the timezone table, which read the same), each in an ADL 2 and in an ADL 1.4 template.

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]

use openehr_its::opt14;
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::validation::validate_archetype_conformance;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::rm_instance::{ValidationKind, ValidationMessage, validate_rm_and_terminology};
use serde_json::{Value, json};

use crate::adl2_leaf_constraints::holds_texts;
use crate::common::first;

const DATE: &str = include_str!("../../../../corpus/templates/dt_date_c_date.opt");
const TIME: &str = include_str!("../../../../corpus/templates/dt_time_c_time.opt");
const DATE_TIME: &str = include_str!("../../../../corpus/templates/dt_date_time_c_date_time.opt");

/// What the ADL 1.4 template of one `rm_type` finds in `value`, with `constraint` as the content
/// of its `C_DATE`, `C_TIME` or `C_DATE_TIME`; its own example has to be right.
fn findings(rm_type: &str, constraint: &str, value: &str) -> Vec<ValidationMessage> {
    let source = match rm_type {
        "DV_DATE" => DATE,
        "DV_TIME" => TIME,
        _ => DATE_TIME,
    };
    let (before, rest) = source
        .split_once("<pattern>")
        .unwrap_or_else(|| panic!("{rm_type}: the template has a pattern"));
    let (_, after) = rest
        .split_once("</pattern>")
        .unwrap_or_else(|| panic!("{rm_type}: the pattern ends"));
    let opt = opt14::from_xml(&format!("{before}{constraint}{after}"))
        .unwrap_or_else(|e| panic!("parse {constraint}: {e}"));
    let wt = build_web_template(&opt).unwrap_or_else(|e| panic!("build {constraint}: {e}"));
    let mut record = example_composition(&wt, DetailLevel::Complete)
        .unwrap_or_else(|e| panic!("the example of {constraint} builds: {e}"));
    let own = validate_archetype_conformance(&record, &wt);
    assert!(
        own.is_empty(),
        "{constraint}: its example is refused: {own:?}"
    );
    let element = first(&mut record, "ELEMENT");
    element.unwrap_or_else(|| panic!("{constraint}: no such element"))["value"] =
        json!({ "_type": rm_type, "value": value });
    validate_archetype_conformance(&record, &wt)
}

/// Holds `pattern`, in a template of each language, to its own example, to `accepted` and to
/// `refused` values.
fn holds(rm_type: &str, pattern: &str, accepted: &[&str], refused: &[&str]) {
    holds_texts(rm_type, pattern, accepted, refused);
    let constraint = format!("<pattern>{pattern}</pattern>");
    for value in accepted {
        let found = findings(rm_type, &constraint, value);
        assert!(found.is_empty(), "{pattern} with {value}: {found:?}");
    }
    for value in refused {
        let found = findings(rm_type, &constraint, value);
        let kinds: Vec<ValidationKind> = found.iter().map(|m| m.kind).collect();
        assert_eq!(
            kinds,
            [ValidationKind::PatternError],
            "{pattern} with {value}: {found:?}"
        );
    }
}

/// `±hh`: "hours-only timezone modifier required, commencing with '+' or '-'; 'Z' also allowed".
#[test]
fn a_zone_of_hours_is_required_as_hours_only() {
    for pattern in ["hh:mm:ss±hh", "hh:mm:ss+hh", "hh:mm:ss-hh"] {
        holds(
            "DV_TIME",
            pattern,
            &[
                "10:30:00+02",
                "10:30:00-05",
                "10:30:00+14",
                "103000-05",
                "10:30:00Z",
                "103000Z",
            ],
            &[
                "10:30:00",
                "103000",
                "10:30:00+02:00",
                "103000-0500",
                "10:30+02",
            ],
        );
    }
}

/// `±hh:mm` and `±hhmm`: "full timezone modifier required, commencing with '+' or '-'; 'Z' also
/// allowed".
#[test]
fn a_full_zone_is_required_with_its_minutes() {
    for pattern in ["hh:mm:ss±hh:mm", "hh:mm:ss±hhmm", "HH:MM:SS+HH:MM"] {
        holds(
            "DV_TIME",
            pattern,
            &[
                "10:30:00+05:30",
                "10:30:00-12:00",
                "10:30:00+14:00",
                "103000-0500",
                "10:30:00.25+02:00",
                "10:30:00Z",
                "103000Z",
            ],
            &["10:30:00", "103000", "10:30:00+02", "103000-05"],
        );
    }
}

/// `Z`: "'Z' required (indicating GMT)".
#[test]
fn a_zone_of_z_is_required_as_z() {
    holds(
        "DV_TIME",
        "hh:mm:ssZ",
        &["10:30:00Z", "103000Z"],
        &["10:30:00", "103000", "10:30:00+00:00", "103000+00"],
    );
}

/// "The absence of a timezone constraint indicates that a timezone modifier is optional."
#[test]
fn a_pattern_without_a_zone_takes_a_time_with_and_without_one() {
    holds(
        "DV_TIME",
        "hh:mm:ss",
        &[
            "10:30:00",
            "103000",
            "10:30:00Z",
            "10:30:00+02",
            "103000-0500",
        ],
        &["10:30", "1030", "10:30+02", "1030-0500"],
    );
}

/// The zone of a date-time belongs to its time; the hyphens of the date are none.
#[test]
fn a_date_time_is_held_to_the_zone_of_its_pattern() {
    holds(
        "DV_DATE_TIME",
        "yyyy-mm-ddThh:mm:??±hh:mm",
        &[
            "2020-06-01T09:30+02:00",
            "2020-06-01T09:30:15-05:00",
            "20200601T0930+0200",
            "20200601T093015Z",
        ],
        &[
            "2020-06-01T09:30:15",
            "20200601T093015",
            "2020-06-01T09:30+02",
        ],
    );
    holds(
        "DV_DATE_TIME",
        "yyyy-mm-ddThh:mm:ssZ",
        &["2020-06-01T09:30:15Z", "20200601T093015Z"],
        &["2020-06-01T09:30:15", "20200601T093015+0000"],
    );
}

/// "`1995-??-XX` [means] any partial date in 1995."
#[test]
fn a_year_as_a_number_is_that_year_only() {
    holds(
        "DV_DATE",
        "1995-??-XX",
        &["1995", "1995-01", "1995-12", "199505"],
        &["1994", "1996", "1996-05", "199605", "1995-05-01"],
    );
}

/// "The 'yyyy' etc. match strings can be replaced by literal date/time numbers."
#[test]
fn a_month_and_a_day_as_a_number_are_those_only() {
    holds(
        "DV_DATE",
        "yyyy-12-dd",
        &["2020-12-01", "20201231"],
        &["2020-11-30", "20200112", "2020-12"],
    );
    holds(
        "DV_DATE",
        "yyyy-mm-31",
        &["2020-01-31", "20201231"],
        &["2020-01-30", "20200130"],
    );
    holds(
        "DV_DATE",
        "yyyy-02-29",
        &["2020-02-29"],
        &["2020-02-28", "2020-03-29"],
    );
}

/// The same for the fields of a time; the fraction of a second is no part of the second.
#[test]
fn an_hour_a_minute_and_a_second_as_a_number_are_those_only() {
    holds(
        "DV_TIME",
        "23:mm:ss",
        &["23:00:00", "235959", "23:30:00+02:00"],
        &["22:59:59", "002300"],
    );
    holds(
        "DV_TIME",
        "hh:59:XX",
        &["00:59", "2359"],
        &["00:58", "5900", "00:59:00"],
    );
    holds(
        "DV_TIME",
        "hh:mm:59",
        &["00:00:59", "235959", "10:30:59.5", "10:30:59,5Z"],
        &["00:00:58", "595900", "10:30:58.59"],
    );
    holds(
        "DV_DATE_TIME",
        "1995-mm-ddT08:00:ss±hh",
        &["1995-05-01T08:00:30+02", "19950501T080030Z"],
        &[
            "1996-05-01T08:00:30+02",
            "1995-05-01T09:00:30+02",
            "1995-05-01T08:00:30",
        ],
    );
}

/// A refusal names the place and the pattern, says what is wrong and repeats nothing of the value.
#[test]
fn a_refusal_names_the_place_and_the_pattern_and_not_the_value() {
    for (rm_type, pattern, value, says) in [
        (
            "DV_TIME",
            "hh:mm:ss±hh",
            "17:43:21",
            "the template requires a timezone of hours only, or Z, which the value lacks",
        ),
        (
            "DV_TIME",
            "hh:mm:ss±hh:mm",
            "17:43:21",
            "the template requires a timezone of hours and minutes, or Z, which the value lacks",
        ),
        (
            "DV_TIME",
            "hh:mm:ssZ",
            "17:43:21",
            "the template requires the timezone Z, which the value lacks",
        ),
        (
            "DV_DATE",
            "1995-??-XX",
            "1987",
            "the pattern gives another number for the year",
        ),
    ] {
        let constraint = format!("<pattern>{pattern}</pattern>");
        let found = findings(rm_type, &constraint, value);
        let [only] = found.as_slice() else {
            panic!("{pattern}: one refusal: {found:?}");
        };
        assert!(only.path.contains("at0004"), "the place: {only:?}");
        assert!(
            only.message.contains(&format!("'{pattern}'")) && only.message.contains(says),
            "the pattern and what is wrong: {only:?}"
        );
        assert!(!only.message.contains(value), "not the value: {only:?}");
    }
}

/// `timezone_validity` of an ADL 1.4 template sees the zone of a compact time (AOM 1.4 `C_TIME`,
/// `C_DATE_TIME`).
#[test]
fn a_timezone_validity_sees_the_zone_of_a_compact_time() {
    let rule = |pattern: &str, validity: u32| {
        format!("<pattern>{pattern}</pattern><timezone_validity>{validity}</timezone_validity>")
    };
    let (time, date_time) = ("HH:MM:SS", "yyyy-mm-ddTHH:MM:SS");
    for (rm_type, pattern, validity, accepted, refused) in [
        ("DV_TIME", time, 1001, "103000-0500", "103000"),
        ("DV_TIME", time, 1001, "103000Z", "10:30:00"),
        ("DV_TIME", time, 1003, "103000", "103000-0500"),
        ("DV_TIME", time, 1003, "10:30:00", "103000+02"),
        (
            "DV_DATE_TIME",
            date_time,
            1001,
            "20200601T103000-0500",
            "20200601T103000",
        ),
        (
            "DV_DATE_TIME",
            date_time,
            1003,
            "2020-06-01T10:30:00",
            "20200601T103000Z",
        ),
    ] {
        let constraint = rule(pattern, validity);
        let found = findings(rm_type, &constraint, accepted);
        assert!(found.is_empty(), "{constraint} with {accepted}: {found:?}");
        let found = findings(rm_type, &constraint, refused);
        let kinds: Vec<ValidationKind> = found.iter().map(|m| m.kind).collect();
        assert_eq!(
            kinds,
            [ValidationKind::PatternError],
            "{constraint} with {refused}: {found:?}"
        );
        assert!(
            found.iter().all(|m| !m.message.contains(refused)),
            "{found:?}"
        );
    }
}

/// A field or a zone beyond its range is refused under every template, by the classes of the
/// value (BASE `foundation_types`, `Time_definitions`: a zone from -12 to +14, no hour 24, no
/// second 60).
#[test]
fn a_field_or_a_zone_beyond_its_range_is_no_date_or_time() {
    let refused = |rm_type: &str, value: &str| -> bool {
        let datum: Value = json!({ "_type": rm_type, "value": value });
        !validate_rm_and_terminology(&datum, rm_type).is_empty()
    };
    for (rm_type, last, beyond) in [
        ("DV_DATE", "1995-12", "1995-13"),
        ("DV_DATE", "199512", "199513"),
        ("DV_DATE", "1995-01-31", "1995-01-32"),
        ("DV_DATE", "19960229", "19950229"),
        ("DV_TIME", "23:00:00", "24:00:00"),
        ("DV_TIME", "230000", "240000"),
        ("DV_TIME", "10:59:00", "10:60:00"),
        ("DV_TIME", "10:30:59", "10:30:60"),
        ("DV_TIME", "103059", "103060"),
        ("DV_TIME", "10:30:00+14:00", "10:30:00+15:00"),
        ("DV_TIME", "103000+14", "103000+15"),
        ("DV_TIME", "10:30:00-12:00", "10:30:00-13:00"),
        ("DV_TIME", "103000+0559", "103000+0560"),
        (
            "DV_DATE_TIME",
            "19951231T235959+1400",
            "19951231T235959+1500",
        ),
        (
            "DV_DATE_TIME",
            "1995-12-31T23:59:59-12:00",
            "1995-12-31T23:59:60-12:00",
        ),
    ] {
        assert!(!refused(rm_type, last), "{rm_type} {last} is valid");
        assert!(refused(rm_type, beyond), "{rm_type} {beyond} is not valid");
    }
}
