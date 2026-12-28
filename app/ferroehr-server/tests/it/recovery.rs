// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What `ferroehr recovery replay` prints (#8361). The acts themselves are
//! tested where they live (`app/ferroehr/tests/it/recovery_replay.rs`). No
//! specification governs a restore: our own design.

use ferroehr::service::admin::recovery::Plan;
use ferroehr::service::admin::recovery::record::COUNTED;
use ferroehr_server::recovery::{last_line, printed};

fn plan() -> Plan {
    Plan {
        attention: vec!["read this first"],
        backup_ends: None,
        since: "2026-12-24T01:00:00Z".to_owned(),
        heard_until: "2026-12-24T09:30:00Z".to_owned(),
        lost_at: "2026-12-24T10:00:00Z".to_owned(),
        records_of_other_systems: 0,
        other_changes: 0,
        acts: Vec::new(),
    }
}

/// The plan opens with the digest `--apply` takes, then with what to know
/// before it is applied; another plan has another digest.
#[test]
fn a_plan_opens_with_its_digest_and_its_warning() {
    let plan = plan();
    let text = printed(&plan).expect("the plan prints");
    let digest = plan.digest().expect("a digest");
    let lines: Vec<&str> = text.lines().take(4).collect();
    assert_eq!(
        lines,
        [
            "{".to_owned(),
            format!("  \"digest\": \"{digest}\","),
            "  \"attention\": [".to_owned(),
            "    \"read this first\"".to_owned()
        ]
    );
    let later = Plan {
        heard_until: "2026-12-24T09:31:00Z".to_owned(),
        ..plan
    };
    assert_ne!(later.digest().expect("a digest"), digest);
}

/// A user disabled over SCIM after the backup is active again after the
/// restore, and the record of it is only counted: the last line never says
/// that nothing is left without naming the count.
#[test]
fn the_last_line_names_the_changes_that_were_only_counted() {
    assert_eq!(
        last_line(&plan()),
        "nothing is left of what the record tells"
    );
    let disabled = Plan {
        other_changes: 1,
        ..plan()
    };
    let line = last_line(&disabled);
    assert!(line.contains("1 changes") && line.contains("identity system"));
}

/// The page asks the repository for each operation the plan counts, so a count
/// of 0 says that there was none.
#[test]
fn the_page_asks_for_every_change_the_plan_counts() {
    let page = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../website/book/src/database-operations.md");
    let page = std::fs::read_to_string(page).expect("the page reads");
    let asked: Vec<&str> = page
        .lines()
        .filter_map(|line| line.split_once("\"subtype=")?.1.split('"').next())
        .flat_map(|named| named.split(','))
        .collect();
    for operation in COUNTED {
        assert!(asked.contains(&operation), "{operation} is not asked for");
    }
}
