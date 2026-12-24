// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The lifecycle state of a version a form edits, as its page draws it.

use openehr_term::codes::VersionLifecycleState;
use serde::Serialize;

use crate::cdr::lifecycle::states_after;

/// The state of a version and those the next one may have (RM 1.2.0 common,
/// "Version Lifecycle").
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct States {
    /// The code of the state, `None` for one of no state.
    pub lifecycle: Option<&'static str>,
    /// The codes of the states the next version may have.
    pub next_states: Vec<&'static str>,
}

impl From<Option<VersionLifecycleState>> for States {
    fn from(state: Option<VersionLifecycleState>) -> Self {
        let next = state.map(states_after).unwrap_or_default();
        Self {
            lifecycle: state.map(VersionLifecycleState::code),
            next_states: next.iter().map(|state| state.code()).collect(),
        }
    }
}
