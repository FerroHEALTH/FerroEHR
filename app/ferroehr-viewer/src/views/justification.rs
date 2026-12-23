// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a page shows of a reason stated for one record: what a refused
//! record offers, and that a stated one holds. Neither carries the reason
//! back to the browser.

use serde::Serialize;

use crate::cdr::purpose::Code;
use crate::cdr::{Cdr, Credential};

/// The refusals a stated reason can answer: no care relationship covers the
/// access, or it rests on a justification of the access policy and states
/// no reason (draft access control decision procedure, Refusals).
const ANSWERED_BY_A_REASON: [&str; 2] = ["refused-no-care-relationship", "refused-reason-missing"];

/// What the page of a refused record offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum Offer {
    /// The refusal is none a reason answers.
    None,
    /// The user may state a purpose and a reason.
    State {
        /// The purposes the CDR accepts; none accepts any code.
        purposes: Vec<Code>,
        /// Whether the refused request already stated a reason, which the
        /// access policy did not admit.
        tried: bool,
    },
    /// The CDR takes no reason, or could not say what it takes.
    Unavailable,
}

impl Offer {
    /// What `cdr` lets the user holding `credential` answer `refusal` with.
    pub async fn of(cdr: &Cdr, credential: &Credential, refusal: Option<&str>) -> Self {
        if !refusal.is_some_and(|code| ANSWERED_BY_A_REASON.contains(&code)) {
            return Self::None;
        }
        match cdr.offered(credential).await {
            Ok(Some(offered)) if offered.takes_a_reason() => Self::State {
                purposes: offered.codes,
                tried: credential.states_a_reason(),
            },
            Ok(_) => Self::Unavailable,
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(kind = ?failure.kind, status = ?failure.status, "the purposes of use did not read");
                Self::Unavailable
            }
        }
    }
}

/// A reason that holds for the record on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Holding {
    /// The purpose of use it was stated for.
    pub purpose: String,
    /// When it ends, in whole seconds since the Unix epoch.
    pub ends: i64,
}
