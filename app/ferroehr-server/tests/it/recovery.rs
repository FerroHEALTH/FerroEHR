// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! When `ferroehr recovery replay` says that a restored store holds what was
//! withdrawn, and when it stops (#8361). The acts themselves are tested where
//! they live (`app/ferroehr/tests/it/recovery_replay.rs`). No specification
//! governs a restore: our own design.

use ferroehr_server::recovery::{covers, whole};
use jiff::Timestamp;

/// The instant `minutes` after 2026-12-24T00:00:00Z.
fn at(minutes: i64) -> Timestamp {
    Timestamp::constant(1_798_070_400 + minutes * 60, 0)
}

/// A repository asked from a later instant than the backup ends leaves a gap
/// nobody looked at, and the refusal names both ends of it.
#[test]
fn a_record_that_starts_after_the_backup_ends_is_refused() {
    let ends = at(60);
    covers(ends, Some(ends)).expect("it starts where the backup ends");
    covers(at(-1440), Some(ends)).expect("it starts before");
    let refused = covers(at(120), Some(ends))
        .expect_err("an hour nobody asked for")
        .to_string();
    for instant in ["2026-12-24T01:00:00Z", "2026-12-24T02:00:00Z"] {
        assert!(refused.contains(instant), "{refused}");
    }
}

/// The replay is whole only with nothing left for a person and with the
/// silence after the last record accepted by its own instant.
#[test]
fn a_silence_is_accepted_by_its_instant_alone() {
    let heard = at(570);
    whole(0, heard, Some(heard)).expect("accepted");
    for accepted in [None, Some(at(600))] {
        let refused = whole(0, heard, accepted).expect_err("not accepted");
        assert!(
            refused
                .to_string()
                .contains("--heard-until 2026-12-24T09:30:00Z"),
            "{refused}"
        );
    }
    let refused = whole(2, heard, Some(heard)).expect_err("two acts are left");
    assert!(refused.to_string().contains("2 acts"), "{refused}");
}
