// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What `ferroehr recovery replay` prints (#8361). The acts themselves are
//! tested where they live (`app/ferroehr/tests/it/recovery_replay.rs`). No
//! specification governs a restore: our own design.

use ferroehr::service::admin::recovery::Plan;
use ferroehr_server::recovery::printed;

/// The plan opens with the digest `--apply` takes, then with what to know
/// before it is applied; another plan has another digest.
#[test]
fn a_plan_opens_with_its_digest_and_its_warning() {
    let plan = Plan {
        attention: vec!["read this first"],
        backup_ends: None,
        since: "2026-12-24T01:00:00Z".to_owned(),
        heard_until: "2026-12-24T09:30:00Z".to_owned(),
        lost_at: "2026-12-24T10:00:00Z".to_owned(),
        records_of_other_systems: 0,
        other_changes: 0,
        acts: Vec::new(),
    };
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
