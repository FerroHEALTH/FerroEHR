// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The lifecycle state of a version, and the states the next one may have.
//!
//! RM 1.2.0 common, "Version Lifecycle": `ORIGINAL_VERSION.lifecycle_state`
//! follows a state machine, and each transition is a new version. A write
//! names the state of the version it makes, since the CDR sets `complete`
//! where a client names none (ITS-REST 1.1.0 overview, "openehr-version and
//! openehr-audit-details").

use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;
use openehr_term::codes::VersionLifecycleState;

/// The header that carries a write's `VERSION.lifecycle_state` (ITS-REST
/// 1.1.0 overview, "openehr-version and openehr-audit-details").
pub const VERSION: &str = "openehr-version";

/// The `openehr-version` value of a write of a version in `state`.
#[must_use]
pub fn version_header(state: VersionLifecycleState) -> String {
    format!("lifecycle_state.code_string=\"{}\"", state.code())
}

/// The state of `version`, `None` for a code of no lifecycle state.
#[must_use]
pub fn state_of<T>(version: &OriginalVersion<T>) -> Option<VersionLifecycleState> {
    VersionLifecycleState::from_code(&version.lifecycle_state.defining_code.code_string)
}

/// The states a version with content may have after one in `state`, the state
/// itself first where a version may stay in it.
///
/// A deletion is no write of content, and a deleted version has none to edit.
#[must_use]
pub fn states_after(state: VersionLifecycleState) -> &'static [VersionLifecycleState] {
    use VersionLifecycleState::{Abandoned, Complete, Deleted, Inactive, Incomplete};
    match state {
        Complete => &[Complete, Incomplete, Inactive],
        Incomplete => &[Incomplete, Complete, Abandoned],
        Inactive => &[Complete, Incomplete],
        Abandoned => &[Incomplete],
        Deleted => &[],
    }
}

/// The state of the code `chosen`, when the version after `version` may have
/// it.
#[must_use]
pub fn next_state<T>(version: &OriginalVersion<T>, chosen: &str) -> Option<VersionLifecycleState> {
    states_after(state_of(version)?)
        .iter()
        .copied()
        .find(|state| state.code() == chosen.trim())
}

#[cfg(test)]
mod tests {
    use openehr_term::codes::VersionLifecycleState::{
        Abandoned, Complete, Deleted, Inactive, Incomplete,
    };

    use super::{states_after, version_header};

    #[test]
    fn a_draft_and_a_finished_version_may_stay_what_they_are() {
        for state in [Complete, Incomplete] {
            assert_eq!(states_after(state).first(), Some(&state));
        }
    }

    #[test]
    fn an_inactive_and_an_abandoned_version_only_come_back_into_use() {
        assert_eq!(states_after(Inactive), [Complete, Incomplete]);
        assert_eq!(states_after(Abandoned), [Incomplete]);
    }

    #[test]
    fn a_deleted_version_has_no_next_one_to_edit() {
        assert!(states_after(Deleted).is_empty());
    }

    #[test]
    fn a_state_travels_by_its_code() {
        assert_eq!(
            version_header(Incomplete),
            "lifecycle_state.code_string=\"553\""
        );
    }
}
