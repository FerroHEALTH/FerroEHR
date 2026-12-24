// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an event says of its values (RM 1.2.0 `INTERVAL_EVENT`).

use serde::Serialize;

/// What an `INTERVAL_EVENT` says of its values: the function that made one of
/// the many in its width (RM 1.2.0 `data_structures`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Summarised {
    /// The code of the function in the openEHR group `event math function`.
    pub code: String,
    /// Its text.
    pub text: Option<String>,
    /// How long the interval is, an ISO 8601 duration.
    pub width: Option<String>,
}

/// `640|actual|`, the function of a value that is the value itself.
const ACTUAL: &str = "640";

impl Summarised {
    /// What the cells `code`, `text` and `width` of an event say, `None` for
    /// a point in time and for an actual value.
    pub(super) fn of(
        code: Option<String>,
        text: Option<String>,
        width: Option<String>,
    ) -> Option<Self> {
        code.filter(|code| code != ACTUAL)
            .map(|code| Self { code, text, width })
    }
}
