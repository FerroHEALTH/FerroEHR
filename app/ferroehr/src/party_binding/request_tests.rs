// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A door read proves the lookup copy current only by a newest binding stamp
//! below the xmin of the snapshot the copy holds (#6875), and the grants copy
//! only by a newest grant stamp below the xmin of its own (#6973).

use std::sync::Arc;

use crate::party_binding::grants::live::revisions::BindingsRead;
use crate::party_binding::grants::live::revisions::{HeldGrants, grants_proven, stamps_read};
use crate::party_binding::live::HeldBindings;

/// A copy at move `generation` holding the snapshot `text`.
fn held(text: &str, generation: u64) -> HeldBindings {
    HeldBindings {
        generation,
        snapshot: Some(Arc::new(text.parse().expect("a snapshot reads"))),
    }
}

/// The unproven verdict for the copy at move `generation`.
fn unproven(generation: u64) -> BindingsRead {
    BindingsRead::Behind {
        changes: None,
        snapshot: None,
        generation,
    }
}

#[test]
fn a_newest_stamp_below_the_held_xmin_proves_the_copy_current() {
    let copy = held("100:105:100,103", 3);
    assert_eq!(
        stamps_read(Some(&copy), 0),
        BindingsRead::Seen,
        "no stamp yet"
    );
    assert_eq!(
        stamps_read(Some(&copy), 99),
        BindingsRead::Seen,
        "below xmin"
    );
}

#[test]
fn a_newest_stamp_at_or_past_the_held_xmin_is_unproven() {
    let copy = held("100:105:100,103", 3);
    assert_eq!(stamps_read(Some(&copy), 100), unproven(3), "a running xid");
    assert_eq!(
        stamps_read(Some(&copy), 101),
        unproven(3),
        "a seen xid past xmin"
    );
    assert_eq!(stamps_read(Some(&copy), 105), unproven(3), "past xmax");
}

#[test]
fn a_copy_never_confirmed_or_a_ride_without_one_is_unproven() {
    let never = HeldBindings::default();
    assert_eq!(stamps_read(Some(&never), 0), unproven(0));
    assert_eq!(stamps_read(None, 0), unproven(0));
    assert_eq!(stamps_read(None, -1), unproven(0), "an unread number");
}

/// A grants copy at move `generation` holding the snapshot `text`.
fn grants(text: &str, generation: u64) -> HeldGrants {
    HeldGrants {
        generation,
        snapshot: Some(Arc::new(text.parse().expect("a snapshot reads"))),
    }
}

#[test]
fn only_a_newest_grant_stamp_below_the_held_xmin_proves_the_grants_copy() {
    let copy = grants("100:105:100,103", 3);
    assert!(grants_proven(Some(&copy), 0), "no stamp yet");
    assert!(grants_proven(Some(&copy), 99), "below xmin");
    assert!(!grants_proven(Some(&copy), 100), "a running xid");
    assert!(!grants_proven(Some(&copy), 101), "a seen xid past xmin");
    assert!(!grants_proven(Some(&copy), 105), "past xmax");
    assert!(
        !grants_proven(Some(&HeldGrants::default()), 0),
        "a copy never loaded"
    );
    assert!(!grants_proven(None, 0), "no copy");
    assert!(!grants_proven(Some(&copy), -1), "an unread number");
}
