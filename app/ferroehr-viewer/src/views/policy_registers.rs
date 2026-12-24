// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A version of one of the CDR's policy registers, as its page draws it.

use serde::Serialize;

use crate::cdr::policy_registers::RegisterVersion;

/// One version of a register.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommittedVersion {
    /// Its number; `0` is the default no one committed.
    pub version: u64,
    /// Who committed it, `None` for the default.
    pub committer: Option<String>,
    /// When it was committed, `None` for the default.
    pub committed: Option<String>,
    /// The register's document, the JSON text the CDR answered.
    pub document: String,
}

impl From<RegisterVersion> for CommittedVersion {
    fn from(read: RegisterVersion) -> Self {
        Self {
            version: read.version,
            committer: read.committer,
            committed: read.committed_at,
            document: read.document.get().to_owned(),
        }
    }
}
