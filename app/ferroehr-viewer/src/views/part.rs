// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One part of a page, read on its own, so a read that fails is drawn as its
//! failure beside the parts that read.

use serde::Serialize;

use crate::cdr::{CdrError, Failure, FailureKind};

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

    /// The part of a read of the CDR's management surface, as [`Part::of`];
    /// an endpoint the CDR has switched off is that, and no fault to log.
    pub fn managed<U>(
        what: &'static str,
        result: Result<U, CdrError>,
        view: impl FnOnce(U) -> T,
    ) -> Self {
        match result {
            Err(error) if error.switched_off() => Self::Failed {
                failure: Failure {
                    kind: FailureKind::Off,
                    ..error.failure()
                },
            },
            result => Self::of(what, result, view),
        }
    }

    /// Whether the CDR has the part's endpoint switched off.
    #[must_use]
    pub const fn is_off(&self) -> bool {
        matches!(
            self,
            Self::Failed {
                failure: Failure {
                    kind: FailureKind::Off,
                    ..
                }
            }
        )
    }
}
