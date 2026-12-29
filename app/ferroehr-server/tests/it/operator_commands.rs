// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The command line of the operator's acts: each names who runs it, and what
//! does not read is refused before anything is opened. The acts themselves are
//! tested where they live (`app/ferroehr/tests/it/operator_acts.rs`). No
//! openEHR spec governs the operation of a server: our own design.

use clap::Parser as _;
use ferroehr_server::Cli;

/// Whether `ferroehr` takes the arguments of `line`.
fn parses(line: &str) -> bool {
    Cli::try_parse_from(std::iter::once("ferroehr").chain(line.split(' '))).is_ok()
}

/// Every act names its operator, for the record it leaves.
#[test]
fn every_act_names_its_operator() {
    for act in [
        "dump /srv/dump",
        "load /srv/dump",
        "integrity verify",
        "integrity rebuild-nodes",
        "archive ehrs",
        "archive restore-ehrs",
        "archive parties",
        "archive restore-parties",
        "audit-delivery list",
        "audit-delivery retry --sink syslog --chain system --record-id 7",
        "audit-delivery retry-all",
        "audit-delivery dismiss --sink syslog --chain system --record-id 7",
        "audit-delivery forget --sink syslog",
        "ehr-access repair",
        "party delete",
        "party-binding rekey",
        "recovery replay --since 2026-12-24T01:00:00Z --lost-at 2026-12-24T10:00:00Z",
        "recovery close --acts ids --reason nothing-ended --since 2026-12-24T01:00:00Z --lost-at 2026-12-24T10:00:00Z",
        "recovery replay --journal",
        "recovery replay --journal --apply 0a --accept-gap",
        "recovery close --journal --acts ids --reason done-again",
        "recovery accept-gap",
        "pmir undone-merges",
        "pmir undone-merge 7d44b88c-4199-4bad-97dc-d78268e01398",
        "pmir decide 7d44b88c-4199-4bad-97dc-d78268e01398",
        "access-log erase",
        "definitions delete-template vitals",
        "definitions delete-archetype openEHR-EHR-OBSERVATION.bp.v1",
        "definitions delete-artefact openEHR-EHR-OBSERVATION.bp.v1.0.0",
        "definitions delete-query org.example::bp 1.0.0",
        "definitions repair-artefact openEHR-EHR-OBSERVATION.bp.v1.0.0",
    ] {
        assert!(!parses(act), "{act}: without an operator");
        assert!(parses(&format!("{act} --operator steward")), "{act}");
    }
}

/// A dump takes every logical format in every container, and no other name; a
/// segment has a positive size.
#[test]
fn a_dump_takes_every_format_and_no_other() {
    for format in ["openehr_canonical_json", "openehr_canonical_xml"] {
        for container in ["", " --compression zip", " --compression 7z"] {
            let line = format!("dump /srv/dump --operator s --logical-format {format}{container}");
            assert!(parses(&line), "{line}");
        }
    }
    for refused in [
        "--logical-format canonical_json",
        "--compression gzip",
        "--encoding utf_8",
        "--segment-split-size big",
        "--segment-split-size 0",
    ] {
        let line = format!("dump /srv/dump --operator s {refused}");
        assert!(!parses(&line), "{line}");
    }
    assert!(!parses("dump --operator s"), "a dump names its directory");
}

/// A version's number is per object, so alone it names one version of every
/// object, never what an operator who names a version means.
#[test]
fn a_version_number_needs_its_object() {
    for step in ["verify", "rebuild-nodes"] {
        let line = format!("integrity {step} --operator s --sys-version 2");
        assert!(!parses(&line), "{line}");
        let line = format!("{line} --vo-id 7d44b88c-4199-4bad-97dc-d78268e01398");
        assert!(parses(&line), "{line}");
    }
}

/// ITS-REST `parameters/path/Qualified_query_name.md`: a name is
/// `[{namespace}::]{query-name}` over `[a-zA-Z0-9_.-]`, and the version to
/// delete is a whole `major.minor.patch`.
#[test]
fn a_query_deletion_reads_its_name_and_version_by_the_its_rest_grammar() {
    for refused in [
        "org.example::aql::probe 1.0.0",
        "org.example::probe 1.0",
        "org.example::probe 01.0.0",
    ] {
        let line = format!("definitions delete-query {refused} --operator s");
        assert!(!parses(&line), "{line}");
    }
}

/// What an act writes is read from a file or standard input: it can name a
/// person, and the process list shows every account a command line.
#[test]
fn an_act_takes_its_input_from_a_file_alone() {
    let record =
        "recovery replay --since 2026-12-24T01:00:00Z --lost-at 2026-12-24T10:00:00Z --operator s";
    assert!(parses(&format!("{record} --record record.json")));
    assert!(!parses(&format!("{record} {{}}")), "{record}");
    let merge = "pmir decide 7d44b88c-4199-4bad-97dc-d78268e01398";
    for act in ["access-log erase", "ehr-access repair", merge] {
        let line = format!("{act} --operator s --input decision.json");
        assert!(parses(&line), "{line}");
        let line = format!("{act} --operator s {{\"reason\":\"theirs\"}}");
        assert!(!parses(&line), "{line}");
    }
}
