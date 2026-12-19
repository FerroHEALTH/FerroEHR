// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One part of a page, read on its own, so a read that fails is drawn as its
//! failure beside the parts that read.

use serde::Serialize;

use crate::cdr::{CdrError, Failure};

/// One part of a page, read on its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum Part<T> {
    /// It read.
    Read {
        /// What it read.
        value: T,
    },
    /// It failed, and the page says how.
    Failed {
        /// How it failed.
        failure: Failure,
    },
}

impl<T> Part<T> {
    /// The part of a read that answered `result`; a failure is logged once,
    /// by its kind and status, under `what`.
    pub fn of<U>(
        what: &'static str,
        result: Result<U, CdrError>,
        view: impl FnOnce(U) -> T,
    ) -> Self {
        match result {
            Ok(read) => Self::Read { value: view(read) },
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(read = what, kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                Self::Failed { failure }
            }
        }
    }
}
